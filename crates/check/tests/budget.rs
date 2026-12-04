//! The free plan budget report: every limit comes from the limits text, never from the compiler.

use std::collections::HashMap;

use check::budget::{self, Limits, Mark, Measured};
use syntax::Source;

const LIMITS: &str = include_str!("../../../targets/cloudflare-free.limits");

const COUNTER: &str = "module Counter
  owns Counter
    id     Id
    count  Int
  port Counters
    query find id
      returns Counter or none
    command save counter

query lookup id
  returns Counter or none
  reads Counters
  does
    Counters.find id

command add amount is Int, to: counter
  writes Counters
  expects EXPECTS a day
  requires amount > 0
  does
    Counters.save counter with count: counter.count + amount
";

fn program(expects: Option<u64>) -> check::ir::Program {
    let text = match expects {
        Some(n) => COUNTER.replace("EXPECTS", &n.to_string()),
        None => COUNTER.replace("  expects EXPECTS a day\n", ""),
    };
    let c = check::check_sources(vec![Source::new("counter.mz", text)]);
    let shown: Vec<String> = c.diags.iter().map(|d| d.to_string()).collect();
    assert!(!c.has_errors(), "{}", shown.join("\n"));
    c.program
}

fn limits(overrides: &[(&str, &str)]) -> Limits {
    let mut text = LIMITS.to_string();
    for (k, v) in overrides {
        text = text
            .lines()
            .map(|l| {
                if l.split_whitespace().next() == Some(k) {
                    format!("{k} {v}")
                } else {
                    l.to_string()
                }
            })
            .collect::<Vec<_>>()
            .join("\n");
    }
    Limits::parse("test.limits", &text).unwrap()
}

fn measured(fuel: u64, ops: usize) -> Measured {
    Measured {
        fuel: (0..ops).map(|op| (op, fuel)).collect::<HashMap<_, _>>(),
        memory_bytes: 64 * 1024,
        worker_bytes: 20 * 1024,
        browser: vec![],
    }
}

fn line<'a>(r: &'a budget::Report, label: &str) -> &'a budget::Line {
    r.lines
        .iter()
        .find(|l| l.label == label)
        .unwrap_or_else(|| panic!("no {label} line in {:?}", r.lines))
}

#[test]
fn writes_without_expects_warn_with_capacity() {
    let p = program(None);
    let r = budget::report(&p, &limits(&[]), &measured(1000, p.ops.len()));
    let w = line(&r, "Writes");
    assert_eq!(w.mark, Mark::Warn);
    assert_eq!(w.text, "Counter.add caps at 100,000 calls a day");
    assert_eq!(
        w.fix.as_deref(),
        Some("declare `expects N a day` on add to turn this into pass or fail")
    );
    assert!(!r.has_errors());
}

#[test]
fn expects_under_the_cap_passes() {
    let p = program(Some(2000));
    let r = budget::report(&p, &limits(&[]), &measured(1000, p.ops.len()));
    let w = line(&r, "Writes");
    assert_eq!(w.mark, Mark::Pass);
    assert_eq!(w.text, "Counter.add expects 2,000 of 100,000 calls a day");
}

#[test]
fn expects_over_the_cap_fails() {
    let p = program(Some(2000));
    let r = budget::report(&p, &limits(&[("d1_rows_written_per_day", "1000")]), &measured(1000, p.ops.len()));
    let w = line(&r, "Writes");
    assert_eq!(w.mark, Mark::Fail);
    assert_eq!(w.text, "Counter.add expects 2,000 calls a day, the free plan allows 1,000");
    assert_eq!(w.fix.as_deref(), Some("move to the Workers paid plan, or lower `expects`"));
    assert!(r.has_errors());
}

#[test]
fn queries_over_the_per_request_limit_fail() {
    let p = program(None);
    let r = budget::report(&p, &limits(&[("d1_queries_per_request", "0")]), &measured(1000, p.ops.len()));
    let q = r
        .lines
        .iter()
        .find(|l| l.label == "Queries" && l.mark == Mark::Fail)
        .expect("a failing Queries line");
    assert!(q.text.ends_with("queries, limit is 0 per request"), "{}", q.text);
    assert_eq!(
        q.fix.as_deref(),
        Some("page it: split the work so each call makes fewer storage calls")
    );
}

#[test]
fn cpu_comes_from_measured_instructions_and_the_limits_file() {
    let p = program(None);
    // 100,000 instructions per ms in the limits file. add loads its counter first (one read), so it runs twice.
    let r = budget::report(&p, &limits(&[]), &measured(100_000, p.ops.len()));
    let c = line(&r, "CPU");
    assert_eq!(c.mark, Mark::Pass);
    assert_eq!(c.text, "2.000 of 10 ms per call (measured)");

    let r = budget::report(&p, &limits(&[("cpu_ms_per_request", "1")]), &measured(100_000, p.ops.len()));
    let c = line(&r, "CPU");
    assert_eq!(c.mark, Mark::Fail);
    assert_eq!(c.text, "Counter.add can use 2.000 ms, limit is 1 ms per call (measured)");
    assert_eq!(
        c.fix.as_deref(),
        Some("do less per call: split the operation, or shorten its lists")
    );
}

#[test]
fn memory_and_size_limits_fail_with_a_fix() {
    let p = program(None);
    let mut m = measured(1000, p.ops.len());
    m.memory_bytes = 2 * 1024 * 1024;
    m.worker_bytes = 2 * 1024 * 1024;
    let r = budget::report(&p, &limits(&[("memory_mb", "1"), ("worker_size_mib", "1")]), &m);
    assert_eq!(line(&r, "Memory").mark, Mark::Fail);
    assert_eq!(line(&r, "Memory").fix.as_deref(), Some("shorten the lists this module holds"));
    assert_eq!(line(&r, "Size").mark, Mark::Fail);
    assert_eq!(line(&r, "Size").fix.as_deref(), Some("split the project into two Workers"));
}

#[test]
fn render_puts_the_fix_under_each_line() {
    let p = program(None);
    let r = budget::report(&p, &limits(&[]), &measured(1000, p.ops.len()));
    let text = budget::render(&p, &r);
    assert!(text.starts_with("Free plan budget\n"), "{text}");
    assert!(text.contains("! Writes    Counter.add caps at 100,000 calls a day\n"), "{text}");
    assert!(text.contains("fix: declare `expects N a day` on add"), "{text}");
}

#[test]
fn limits_file_errors_end_with_a_fix() {
    let cases = [
        ("cpu_ms_per_request\n", "test.limits:1: a limit line is `name number`"),
        ("cpu_ms_per_request ten\n", "test.limits:1: `ten` is not a whole number"),
        ("note nothing here\n", "test.limits: missing `requests_per_day`"),
    ];
    for (text, want) in cases {
        let e = Limits::parse("test.limits", text).unwrap_err();
        let mut lines = e.lines();
        assert_eq!(lines.next(), Some(want));
        let last = lines.last().unwrap_or_default();
        assert!(last.trim_start().starts_with("fix: "), "{e}");
    }
}

#[test]
fn the_shipped_limits_file_parses() {
    let l = Limits::parse("cloudflare-free.limits", LIMITS).unwrap();
    assert_eq!(l.get("cpu_ms_per_request"), 10);
    assert_eq!(l.get("d1_queries_per_request"), 50);
}

#[test]
fn declared_loads_add_up_across_operations() {
    let text = COUNTER.replace("EXPECTS", "70000").replace(
        "  does\n    Counters.save counter with count: counter.count + amount\n",
        "  does\n    Counters.save counter with count: counter.count + amount\n\ncommand reset counter\n  writes Counters\n  expects 70000 a day\n  does\n    Counters.save counter with count: 0\n",
    );
    let c = check::check_sources(vec![Source::new("counter.mz", text)]);
    assert!(!c.has_errors(), "{:?}", c.diags.iter().map(|d| d.to_string()).collect::<Vec<_>>());
    let p = c.program;
    let r = budget::report(&p, &limits(&[]), &measured(1000, p.ops.len()));
    let together: Vec<&budget::Line> = r.lines.iter().filter(|l| l.text.starts_with("together")).collect();
    let w = together.iter().find(|l| l.label == "Writes").expect("a Writes total");
    assert_eq!(w.mark, Mark::Fail);
    assert_eq!(
        w.text,
        "together add, reset expect 140,000 rows written a day, the free plan allows 100,000"
    );
    assert_eq!(
        w.fix.as_deref(),
        Some("lower the `expects` lines, or move to the Workers paid plan")
    );
}

#[test]
fn a_list_up_to_its_maximum_counts_toward_memory() {
    let text = COUNTER
        .replace("    count  Int\n", "    count  Int\n    marks  List of Int up to 10000000\n")
        .replace("  expects EXPECTS a day\n", "");
    let c = check::check_sources(vec![Source::new("counter.mz", text)]);
    assert!(!c.has_errors(), "{:?}", c.diags.iter().map(|d| d.to_string()).collect::<Vec<_>>());
    let p = c.program;
    let r = budget::report(&p, &limits(&[("memory_mb", "64")]), &measured(1000, p.ops.len()));
    let m = line(&r, "Memory");
    assert_eq!(m.mark, Mark::Fail, "{}", m.text);
    assert!(m.text.ends_with("limit is 64 MB per request (worst case)"), "{}", m.text);
}

#[test]
fn render_groups_operations_that_share_a_cap() {
    let text = COUNTER.replace("  expects EXPECTS a day\n", "").replace(
        "command add",
        "command bump amount is Int, to: counter\n  writes Counters\n  requires amount > 0\n  does\n    Counters.save counter with count: counter.count + amount\n\ncommand add",
    );
    let c = check::check_sources(vec![Source::new("counter.mz", text)]);
    assert!(!c.has_errors());
    let p = c.program;
    let r = budget::report(&p, &limits(&[]), &measured(1000, p.ops.len()));
    let shown = budget::render(&p, &r);
    assert!(shown.contains("! Writes    2 operations cap at 100,000 calls a day\n"), "{shown}");
    assert!(shown.contains("            Counter.bump, Counter.add\n"), "{shown}");
    assert!(shown.contains("fix: declare `expects N a day` on each"), "{shown}");
    assert!(!shown.contains("Counter.add caps at"), "{shown}");
}

#[test]
fn listing_every_row_counts_the_rows_it_can_read() {
    let text = "module Counter
  owns Counter
    id     Id
    count  Int
  port Counters
    query all
      returns List of Counter up to 1000
    command save counter

query everyone
  returns List of Counter up to 1000
  reads Counters
  does
    Counters.all
";
    let c = check::check_sources(vec![Source::new("counter.mz", text)]);
    assert!(!c.has_errors(), "{:#?}", c.diags);
    let p = &c.program;
    let io = budget::request_io(p, 0);
    assert_eq!((io.reads, io.rows), (1, 1000));
    assert_eq!(budget::io_text(io), "0 writes, 1 read, up to 1000 rows");
    let lim = Limits::parse("test.limits", LIMITS).unwrap();
    let r = budget::report(
        p,
        &lim,
        &Measured {
            fuel: HashMap::new(),
            memory_bytes: 0,
            worker_bytes: 0,
            browser: vec![],
        },
    );
    let text = budget::render(p, &r);
    // 5,000,000 rows a day, 1,000 rows a call.
    assert!(text.contains("Counter.everyone caps at 5,000 calls a day"), "{text}");
}

/// A page's presenter runs in the browser and costs the Worker nothing, unless the module named
/// as presenter touches storage: then it's still a Worker route and still counted.
#[test]
fn only_a_presenter_with_no_ports_leaves_the_budget() {
    let text = "module Counter
  owns Counter
    id     Id
    count  Int
  port Counters
    query all
      returns List of Counter up to 1000
    command save counter

query start
  returns Counter
  does
    Counter with id: \"a\", count: 0

query everyone
  returns List of Counter up to 1000
  reads Counters
  does
    Counters.all
";
    let c = check::check_sources(vec![Source::new("counter.mz", text)]);
    assert!(!c.has_errors(), "{:#?}", c.diags);
    let p = &c.program;
    let lim = Limits::parse("test.limits", LIMITS).unwrap();
    let with = |browser: Vec<usize>| {
        let r = budget::report(
            p,
            &lim,
            &Measured {
                fuel: HashMap::new(),
                memory_bytes: 0,
                worker_bytes: 0,
                browser,
            },
        );
        budget::render(p, &r)
    };
    // Named as a presenter, but it reads Counters: still counted.
    assert!(with(vec![0]).contains("Counter.everyone caps at 5,000 calls a day"));
    assert!(with(vec![]).contains("Counter.everyone caps at 5,000 calls a day"));
}
