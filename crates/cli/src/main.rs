//! `maui`: the command line tool for the Maui language.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode};

use check::budget::{self, Limits, Measured};
use check::ir::{OpId, Program};
use check::Checked;
use syntax::{Diag, Source};

const REFERENCE: &str = include_str!("../../../docs/REFERENCE.md");
const DEFAULT_LIMITS: &str = include_str!("../../../targets/cloudflare-free.limits");
const LIMITS_FILE: &str = "targets/cloudflare-free.limits";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const NEW_MODULE: &str = include_str!("new/module.mz");
const NEW_SCREEN: &str = include_str!("new/screen.mz");
const NEW_PAGE: &str = include_str!("new/index.html");
const NEW_CSS: &str = include_str!("new/app.css");

const USAGE: &str = "  ▲   ▲
 ( ^ᴥ^ )   maui: a language for agents, read by people
           named for a little French bulldog and very good buddy

  maui new NAME        create a project that already deploys
  maui check [PATH]    parse, run every check, print the margin marks and the budget
  maui read FILE       show a module with its margin marks
  maui dev [PATH]      preview the app's pages in a browser, with no account and no Node
  maui deploy [PATH]   compile and deploy to Cloudflare Workers
  maui teach [PATH]    write the language reference into the agent's instructions file
  maui ship MESSAGE    record a change (not built yet)

Start with `maui new hello`, then `maui check` inside it.
";

const COMMANDS: [&str; 7] = ["new", "check", "read", "dev", "deploy", "teach", "ship"];

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let cmd = args.first().map(|s| s.as_str()).unwrap_or("");
    let arg = args.get(1).map(|s| s.as_str());
    let result = match cmd {
        "check" => cmd_check(arg.unwrap_or(".")),
        "read" => match arg {
            Some(f) => cmd_read(f),
            None => Err("maui read needs a file\n  fix: run `maui read account.mz`".into()),
        },
        "deploy" => cmd_deploy(arg.unwrap_or(".")),
        "dev" => cmd_dev(arg.unwrap_or(".")),
        "new" => match arg {
            Some(n) => cmd_new(n),
            None => Err("maui new needs a project name\n  fix: run `maui new counter`".into()),
        },
        "teach" => cmd_teach(arg.unwrap_or(".")),
        "ship" => Err(
            "maui ship is not built yet; it's still being house-trained\n  fix: commit with git for now; ship arrives in build step 9"
                .into(),
        ),
        "" | "help" | "--help" | "-h" => {
            print!("{USAGE}");
            Ok(true)
        }
        other => Err(match syntax::closest(other, COMMANDS) {
            Some(c) => format!("unknown command `{other}`\n  fix: did you mean `maui {c}`?"),
            None => format!("unknown command `{other}`\n  fix: run one of: {}", COMMANDS.join(", ")),
        }),
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

// ---- loading ----

struct Project {
    root: PathBuf,
    sources: Vec<Source>,
}

fn load(path: &str) -> Result<Project, String> {
    let p = Path::new(path);
    if !p.exists() {
        return Err(format!("{path} does not exist\n  fix: pass a .mz file or a folder of them"));
    }
    let root = if p.is_file() {
        p.parent().map(|d| d.to_path_buf()).unwrap_or_else(|| PathBuf::from("."))
    } else {
        p.to_path_buf()
    };
    let root = if root.as_os_str().is_empty() { PathBuf::from(".") } else { root };
    let mut files = Vec::new();
    collect(&root, &mut files);
    files.sort();
    if files.is_empty() {
        return Err(format!(
            "no .mz files in {}\n  fix: run `maui new NAME` to start a project",
            root.display()
        ));
    }
    let mut sources = Vec::new();
    for f in files {
        let text = std::fs::read_to_string(&f).map_err(|e| format!("can't read {}: {e}", f.display()))?;
        sources.push(Source::new(f.display().to_string(), text));
    }
    Ok(Project { root, sources })
}

fn collect(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || name == "target" || name == "node_modules" {
            continue;
        }
        if path.is_dir() {
            collect(&path, out);
        } else if path.extension().and_then(|x| x.to_str()) == Some("mz") {
            out.push(path);
        }
    }
}

fn limits(root: &Path) -> Result<Limits, String> {
    let mut dir = std::fs::canonicalize(root).unwrap_or(root.to_path_buf());
    loop {
        let candidate = dir.join(LIMITS_FILE);
        if candidate.is_file() {
            let text = std::fs::read_to_string(&candidate).map_err(|e| e.to_string())?;
            return Limits::parse(&candidate.display().to_string(), &text);
        }
        if !dir.pop() {
            break;
        }
    }
    Limits::parse("built-in cloudflare-free.limits", DEFAULT_LIMITS)
}

// ---- the full check ----

struct Run {
    checked: Checked,
    reports: HashMap<OpId, wasm::OpReport>,
    budget: Option<budget::Report>,
    runtime_diags: Vec<Diag>,
}

impl Run {
    fn errors(&self) -> bool {
        self.checked.has_errors()
            || self.runtime_diags.iter().any(|d| d.is_error())
            || self.budget.as_ref().map(|b| b.has_errors()).unwrap_or(false)
    }
}

fn op_key(p: &Program, op: OpId) -> u64 {
    // An operation's results depend on its own text, its module headers and everything it calls.
    let mut h = std::collections::hash_map::DefaultHasher::new();
    VERSION.hash(&mut h);
    // A rebuilt compiler may check differently, so its build counts too.
    if let Some(m) = std::env::current_exe().ok().and_then(|e| std::fs::metadata(e).ok()) {
        m.len().hash(&mut h);
        m.modified().ok().hash(&mut h);
    }
    let mut seen = Vec::new();
    let mut stack = vec![op];
    while let Some(o) = stack.pop() {
        if seen.contains(&o) {
            continue;
        }
        seen.push(o);
        let info = &p.ops[o];
        info.text.hash(&mut h);
        let m = &p.mods[info.module];
        let header_end = m
            .ast
            .items
            .first()
            .map(|_| {
                m.src
                    .lines
                    .iter()
                    .position(|l| l.starts_with("query ") || l.starts_with("command "))
                    .unwrap_or(m.src.lines.len())
            })
            .unwrap_or(m.src.lines.len());
        m.src.lines[..header_end].hash(&mut h);
        for &u in &m.uses {
            let um = &p.mods[u];
            let end = um
                .src
                .lines
                .iter()
                .position(|l| l.starts_with("query ") || l.starts_with("command "))
                .unwrap_or(um.src.lines.len());
            um.src.lines[..end].hash(&mut h);
        }
        stack.extend(check::ir::callees(info));
    }
    h.finish()
}

struct Cache {
    path: PathBuf,
    entries: HashMap<u64, (u64, usize, usize)>,
}

impl Cache {
    fn open(root: &Path) -> Cache {
        let path = root.join(".maui").join("cache");
        let mut entries = HashMap::new();
        if let Ok(text) = std::fs::read_to_string(&path) {
            for l in text.lines() {
                let v: Vec<u64> = l.split_whitespace().filter_map(|x| x.parse().ok()).collect();
                if let [k, fuel, ex, gen] = v.as_slice() {
                    entries.insert(*k, (*fuel, *ex as usize, *gen as usize));
                }
            }
        }
        Cache { path, entries }
    }
    fn save(&self) {
        if let Some(d) = self.path.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let mut lines: Vec<String> = self.entries.iter().map(|(k, (f, e, g))| format!("{k} {f} {e} {g}")).collect();
        lines.sort();
        let _ = std::fs::write(&self.path, lines.join("\n") + "\n");
    }
}

fn full_check(project: &Project) -> Result<Run, String> {
    let checked = check::check_sources(project.sources.clone());
    if checked.has_errors() {
        return Ok(Run {
            checked,
            reports: HashMap::new(),
            budget: None,
            runtime_diags: vec![],
        });
    }
    let p = &checked.program;
    let test_wasm = wasm::compile(p, true);
    let mut runner = wasm::Runner::new(p, &test_wasm).map_err(|e| format!("{e}\n  fix: report this as a compiler bug"))?;
    let mut cache = Cache::open(&project.root);
    let mut reports = HashMap::new();
    let mut runtime_diags = Vec::new();
    let mut fuel = HashMap::new();
    for op in 0..p.ops.len() {
        let key = op_key(p, op);
        if let Some((f, ex, gen)) = cache.entries.get(&key).copied() {
            if ex == p.ops[op].examples.len() {
                let rep = wasm::OpReport {
                    examples: vec![true; ex],
                    ensures_broken: vec![false; p.ops[op].ensures.len()],
                    generated: gen,
                    max_fuel: f,
                    diags: vec![],
                };
                fuel.insert(op, f);
                reports.insert(op, rep);
                continue;
            }
        }
        let rep = runner.check_op(op);
        if rep.diags.is_empty() {
            cache.entries.insert(key, (rep.max_fuel, rep.examples.len(), rep.generated));
        } else {
            cache.entries.remove(&key);
        }
        fuel.insert(op, rep.max_fuel);
        runtime_diags.extend(rep.diags.iter().cloned());
        reports.insert(op, rep);
    }
    cache.save();
    let mut browser = Vec::new();
    for page in page_sources(&project.root) {
        runtime_diags.extend(check::view::check_page(p, &page));
        browser.extend(check::view::presenter(p, &page));
    }
    let lim = limits(&project.root)?;
    let worker = wasm::worker::build(p, "app", None, &read_pages(&project.root));
    let worker_bytes = (worker.wasm.len() + worker.entry.len() + worker.host.len() + worker.assets_js.len() + worker.schema.len()) as u64;
    let memory_bytes = runner.memory_bytes();
    let report = budget::report(
        p,
        &lim,
        &Measured {
            fuel,
            memory_bytes,
            worker_bytes,
            browser,
        },
    );
    Ok(Run {
        checked,
        reports,
        budget: Some(report),
        runtime_diags,
    })
}

fn print_diags(run: &Run) {
    for d in run.checked.diags.iter().chain(run.runtime_diags.iter()) {
        println!("{d}\n");
    }
}

fn cmd_check(path: &str) -> Result<bool, String> {
    let project = load(path)?;
    let run = full_check(&project)?;
    print_diags(&run);
    let p = &run.checked.program;
    let bad_files: Vec<&str> = run
        .checked
        .diags
        .iter()
        .chain(run.runtime_diags.iter())
        .filter(|d| d.is_error())
        .map(|d| d.file.as_str())
        .collect();
    let width = p.mods.iter().map(|m| m.name.len()).max().unwrap_or(0).max(20) + 4;
    let failed: Vec<bool> = p.mods.iter().map(|m| bad_files.contains(&m.src.path.as_str())).collect();
    for (mi, m) in p.mods.iter().enumerate() {
        // A module that uses a failed one can't be called checked.
        let blocked = m.uses.iter().find(|u| failed[**u]).map(|u| p.mods[*u].name.as_str());
        match (failed[mi], blocked) {
            (true, _) => println!("{:width$}✗ failed", m.name),
            (false, Some(u)) => println!("{:width$}✗ uses {u}, which failed", m.name),
            (false, None) => println!("{:width$}✓ checked", m.name),
        }
        if let Some(b) = &run.budget {
            let ops: Vec<&budget::OpBudget> = b.ops.iter().filter(|o| p.ops[o.op].module == mi).collect();
            let ow = ops.iter().map(|o| p.ops[o.op].name.len()).max().unwrap_or(0) + 2;
            for o in ops {
                let rep = run.reports.get(&o.op);
                let ex = rep.map(|r| r.examples.iter().filter(|x| **x).count()).unwrap_or(0);
                let total = p.ops[o.op].examples.len();
                let gen = rep.map(|r| r.generated).unwrap_or(0);
                println!("  {:ow$}{}", p.ops[o.op].name, budget::io_text(o.io));
                println!("  {:ow$}{}", "", budget::cpu_text(o));
                println!("  {:ow$}{}", "", tests_text(ex, total, gen));
            }
        }
    }
    if !run.checked.has_errors() {
        for page in page_sources(&project.root) {
            let name = page
                .path
                .strip_prefix(&format!("{}/", project.root.display()))
                .unwrap_or(&page.path)
                .to_string();
            let mark = if bad_files.contains(&page.path.as_str()) {
                "✗ failed"
            } else {
                "✓ checked against the operations"
            };
            println!("{name:width$}{mark}");
        }
    }
    let page_failure = if run.errors() || read_pages(&project.root).is_empty() {
        None
    } else {
        let index = project.root.join("pages/index.html");
        let shown = "pages/index.html";
        match browser_check(&project, &run) {
            PageRun::Pass(text) => {
                println!("{shown:width$}✓ opened in Chrome: {text}");
                None
            }
            PageRun::Skipped(text) => {
                println!("{shown:width$}- {text}");
                None
            }
            PageRun::Fail(text) => {
                println!("{shown:width$}✗ failed in Chrome");
                Some(page_failure_text(&index, &text))
            }
        }
    };
    // Parse failures leave modules out of the program; name their files.
    for s in &project.sources {
        if !p.mods.iter().any(|m| m.src.path == s.path) {
            println!("{} ✗ did not parse", s.path);
        }
    }
    println!();
    match &run.budget {
        Some(b) => print!("{}", budget::render(p, b)),
        None => println!("Free plan budget\n  not computed: fix the errors above first"),
    }
    let errors = run
        .checked
        .diags
        .iter()
        .chain(run.runtime_diags.iter())
        .filter(|d| d.is_error())
        .count()
        + run
            .budget
            .as_ref()
            .map(|b| b.lines.iter().filter(|l| l.mark == budget::Mark::Fail).count())
            .unwrap_or(0);
    let errors = errors + usize::from(page_failure.is_some());
    if let Some(text) = &page_failure {
        println!("\n{text}");
    }
    let warnings = run.checked.diags.iter().filter(|d| !d.is_error()).count();
    // A `!` in the budget is a warning too; the dog notices.
    let budget_warnings = run
        .budget
        .as_ref()
        .map(|b| b.lines.iter().filter(|l| l.mark == budget::Mark::Warn).count())
        .unwrap_or(0);
    println!();
    if errors > 0 {
        println!("{errors} error{}, {warnings} warning{}", plural(errors), plural(warnings));
    } else {
        println!(
            "ok: {} module{}, {} operation{}, {warnings} warning{}{}. {}",
            p.mods.len(),
            plural(p.mods.len()),
            p.ops.len(),
            plural(p.ops.len()),
            plural(warnings),
            match budget_warnings {
                0 => String::new(),
                n => format!(", {n} budget warning{}", plural(n)),
            },
            if warnings == 0 && budget_warnings == 0 {
                "Maui does a happy wiggle."
            } else {
                "Maui is happy, with a few notes above."
            }
        );
    }
    Ok(!run.errors() && page_failure.is_none())
}

/// A page that broke in Chrome, pointed at the form that failed when one did, else the top of the page.
fn page_failure_text(index: &Path, problem: &str) -> String {
    let src = std::fs::read_to_string(index).unwrap_or_default();
    let op = problem.split_whitespace().next().unwrap_or("");
    let (line, text) = src
        .lines()
        .enumerate()
        .find(|(_, l)| op.contains('/') && l.contains(&format!("data-maui=\"{op}\"")))
        .map(|(i, l)| (i + 1, l))
        .unwrap_or((1, src.lines().next().unwrap_or("")));
    let n = line.to_string();
    let pad = " ".repeat(n.len());
    format!(
        "error: the page failed in Chrome: {problem}\n  --> {}:{line}:1\n{pad} |\n{n} | {text}\n{pad} |\n{pad} = fix: run `maui dev`, open the page and read the browser console",
        index.display()
    )
}

/// How an operation's examples and generated inputs went, as `check` shows it.
fn tests_text(passed: usize, total: usize, generated: usize) -> String {
    let examples = match total {
        0 => "no examples".to_string(),
        1 => format!("{passed} of 1 example"),
        _ => format!("{passed} of {total} examples"),
    };
    format!("{examples}, {generated} generated input{}", plural(generated))
}

fn plural(n: usize) -> &'static str {
    if n == 1 {
        ""
    } else {
        "s"
    }
}

fn cmd_read(file: &str) -> Result<bool, String> {
    let project = load(file)?;
    let run = full_check(&project)?;
    let target = Path::new(file);
    let src = project
        .sources
        .iter()
        .find(|s| Path::new(&s.path) == target || std::fs::canonicalize(&s.path).ok() == std::fs::canonicalize(target).ok())
        .ok_or_else(|| format!("{file} is not a .mz file\n  fix: pass a module file such as account.mz"))?;
    let mut marks: HashMap<usize, &str> = HashMap::new();
    for d in run.checked.diags.iter().chain(run.runtime_diags.iter()) {
        if d.file == src.path && d.is_error() {
            marks.insert(d.line, "✗");
        }
    }
    let p = &run.checked.program;
    if let Some(mi) = p.mods.iter().position(|m| m.src.path == src.path) {
        for (oi, op) in p.ops.iter().enumerate().filter(|(_, o)| o.module == mi) {
            let rep = run.reports.get(&oi);
            for (_, sp) in &op.requires {
                marks.entry(sp.line).or_insert("~");
            }
            for (k, (_, sp)) in op.ensures.iter().enumerate() {
                let broken = rep.map(|r| r.ensures_broken.get(k).copied().unwrap_or(false)).unwrap_or(false);
                marks.insert(sp.line, if broken { "✗" } else { "~" });
            }
            for (k, ex) in op.examples.iter().enumerate() {
                let ok = rep.map(|r| r.examples.get(k).copied().unwrap_or(false)).unwrap_or(false);
                marks.entry(ex.span.line).or_insert_with(|| if ok { "✓" } else { "✗" });
            }
        }
    }
    for d in run
        .checked
        .diags
        .iter()
        .chain(run.runtime_diags.iter())
        .filter(|d| d.file == src.path)
    {
        println!("{d}\n");
    }
    for (i, line) in src.lines.iter().enumerate() {
        if i + 1 == src.lines.len() && line.is_empty() {
            break;
        }
        let mark = marks.get(&(i + 1)).copied().unwrap_or(" ");
        if line.is_empty() {
            println!();
        } else {
            println!("{mark} {line}");
        }
    }
    Ok(!run.errors())
}

// ---- deploy ----

fn project_name(root: &Path) -> String {
    let base = std::fs::canonicalize(root)
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()))
        .unwrap_or_else(|| "maui-app".into());
    let mut s: String = base
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    s = s.trim_matches('-').to_string();
    if s.is_empty() {
        "maui-app".into()
    } else {
        s
    }
}

fn keychain_token() -> Option<String> {
    let out = Command::new("security")
        .args(["find-generic-password", "-s", "maui", "-a", "cloudflare", "-w"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let t = String::from_utf8_lossy(&out.stdout).trim().to_string();
    (!t.is_empty()).then_some(t)
}

fn cmd_deploy(path: &str) -> Result<bool, String> {
    let project = load(path)?;
    let run = full_check(&project)?;
    if run.errors() {
        print_diags(&run);
        if let Some(b) = &run.budget {
            print!("{}", budget::render(&run.checked.program, b));
        }
        return Err("deploy refused: the check has errors\n  fix: run `maui check` and fix every error first".into());
    }
    let p = &run.checked.program;
    // A field whose stored kind changed would make the rows already saved unreadable.
    let columns_file = project.root.join(".maui").join("columns");
    if let Ok(previous) = std::fs::read_to_string(&columns_file) {
        if let Some((msg, fix)) = check::sql::changed_columns(&previous, p).into_iter().next() {
            return Err(format!("deploy refused: {msg}\n  fix: {fix}"));
        }
    }
    let name = project_name(&project.root);
    let dir = project.root.join(".maui").join("worker");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let id_file = project.root.join(".maui").join("d1-id");
    let mut db_id = std::fs::read_to_string(&id_file)
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let pages = read_pages(&project.root);
    write_worker(p, &name, db_id.as_deref(), &dir, &pages)?;
    println!("built the Worker in {}", dir.display());
    let Some(token) = keychain_token() else {
        return Err(format!(
            "no Cloudflare API token in the keychain\n  the Worker is built in {}; `maui dev` previews it with no account\n  fix: run `security add-generic-password -s maui -a cloudflare -w` and paste a token with Workers and D1 edit rights",
            dir.display()
        ));
    };
    let cf = Cloudflare { token };
    let account = cf.account()?;
    let needs_db = p.port_ops.iter().any(|po| po.port_kind == check::ir::PortKind::Storage);
    if needs_db && db_id.is_none() {
        let body = cf.call(
            "POST",
            &format!("accounts/{account}/d1/database"),
            Some(&format!("{{\"name\":\"{name}\"}}")),
            &[],
        )?;
        let id = json_str(&body, "uuid").ok_or_else(|| {
            format!(
                "Cloudflare made the database but sent no id\n  fix: find the database `{name}` in the dashboard and put its id in {}",
                id_file.display()
            )
        })?;
        std::fs::write(&id_file, &id).map_err(|e| e.to_string())?;
        println!("made the D1 database {name}");
        db_id = Some(id);
        write_worker(p, &name, db_id.as_deref(), &dir, &pages)?;
    }
    // One multipart upload: the metadata, then every module.
    let mut bindings = String::new();
    if let (true, Some(id)) = (needs_db, &db_id) {
        bindings = format!("{{\"type\":\"d1\",\"name\":\"DB\",\"id\":\"{id}\"}}");
    }
    let metadata = format!("{{\"main_module\":\"index.js\",\"compatibility_date\":\"{COMPATIBILITY_DATE}\",\"bindings\":[{bindings}]}}");
    std::fs::write(dir.join("metadata.json"), &metadata).map_err(|e| e.to_string())?;
    let part = |field: &str, file: &str, ty: &str| format!("{field}=@{};type={ty}", dir.join(file).display());
    let form = [
        part("metadata", "metadata.json", "application/json"),
        part("index.js", "index.js", "application/javascript+module"),
        part("host.js", "host.js", "application/javascript+module"),
        part("assets.js", "assets.js", "application/javascript+module"),
        part("schema.js", "schema.js", "application/javascript+module"),
        part("app.wasm", "app.wasm", "application/wasm"),
    ];
    cf.call("PUT", &format!("accounts/{account}/workers/scripts/{name}"), None, &form)?;
    cf.call(
        "POST",
        &format!("accounts/{account}/workers/scripts/{name}/subdomain"),
        Some("{\"enabled\":true}"),
        &[],
    )?;
    let sub = cf.call("GET", &format!("accounts/{account}/workers/subdomain"), None, &[])?;
    let url = match json_str(&sub, "subdomain") {
        Some(s) => format!("https://{name}.{s}.workers.dev"),
        None => "your workers.dev address (pick a subdomain in the Cloudflare dashboard first)".into(),
    };
    std::fs::write(&columns_file, check::sql::snapshot(p)).map_err(|e| e.to_string())?;
    println!("\nlive at {url}\nMaui is on the internet now, for free.\n");
    println!("Anyone with the address can use it. To make people sign in, open the Worker in the\nCloudflare dashboard, Settings, Domains & Routes, and turn on Cloudflare Access. Then set\nPOLICY_AUD and TEAM_DOMAIN from that dialog as the Worker's variables, and the app checks\nevery request's sign-in too. Until then Session.email is \"\" for everyone.\n");
    if let Some(b) = &run.budget {
        print!("{}", budget::render(p, b));
    }
    Ok(true)
}

const COMPATIBILITY_DATE: &str = "2026-09-01";

/// Cloudflare's API, called with the `curl` that ships with macOS, Linux and Windows,
/// so deploying needs no Node and no extra crate. The token goes to curl on standard
/// input, never on its command line, where other programs could read it.
struct Cloudflare {
    token: String,
}

impl Cloudflare {
    fn account(&self) -> Result<String, String> {
        let body = self.call("GET", "accounts", None, &[])?;
        // Deploying into whichever account Cloudflare lists first could be the wrong one.
        let n = result_objects(&body);
        if n > 1 {
            return Err(format!(
                "the token can see {n} Cloudflare accounts, and deploy won't guess which one\n  fix: make a token scoped to the one account to deploy to"
            ));
        }
        json_str(&body, "id").ok_or_else(|| {
            "the token can't see any Cloudflare account\n  fix: make a token with Account: Workers Scripts and D1 edit rights".to_string()
        })
    }

    fn call(&self, method: &str, path: &str, json: Option<&str>, form: &[String]) -> Result<String, String> {
        use std::io::Write;
        use std::process::Stdio;
        let url = format!("https://api.cloudflare.com/client/v4/{path}");
        let mut cmd = Command::new("curl");
        cmd.args(["-sS", "-K", "-", "-X", method, &url]);
        if let Some(j) = json {
            cmd.args(["-H", "content-type: application/json", "--data-binary", j]);
        }
        for f in form {
            cmd.args(["-F", f]);
        }
        let mut child = cmd
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("could not run curl: {e}\n  fix: install curl, which deploy uses to reach Cloudflare"))?;
        let config = format!("header = \"Authorization: Bearer {}\"\n", self.token.replace('"', ""));
        child
            .stdin
            .take()
            .ok_or("curl has no input")?
            .write_all(config.as_bytes())
            .map_err(|e| e.to_string())?;
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        let body = String::from_utf8_lossy(&out.stdout).to_string();
        if !out.status.success() {
            return Err(format!(
                "could not reach Cloudflare: {}\n  fix: check the network connection and run `maui deploy` again",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        if !body.replace(' ', "").contains("\"success\":true") {
            let why = json_str(&body, "message").unwrap_or_else(|| body.chars().take(300).collect());
            return Err(format!(
                "Cloudflare said no to {method} {path}: {why}\n  fix: check that the token has Workers Scripts and D1 edit rights on this account"
            ));
        }
        Ok(body)
    }
}

/// The first string value of `key` in a JSON text. Enough for Cloudflare's replies, which
/// put the field this tool needs first; it saves a JSON crate.
/// How many objects the reply's `result` array holds, at its top level.
fn result_objects(body: &str) -> usize {
    let Some(at) = body.find("\"result\"") else { return 0 };
    let rest = &body[at + 8..];
    let Some(open) = rest.find(|c: char| !c.is_whitespace() && c != ':') else {
        return 0;
    };
    if !rest[open..].starts_with('[') {
        return 0;
    }
    let (mut depth, mut count, mut in_str, mut escaped) = (0usize, 0usize, false, false);
    for c in rest[open..].chars() {
        if in_str {
            match (escaped, c) {
                (true, _) => escaped = false,
                (false, '\\') => escaped = true,
                (false, '"') => in_str = false,
                _ => {}
            }
            continue;
        }
        match c {
            '"' => in_str = true,
            '[' | '{' => {
                if c == '{' && depth == 1 {
                    count += 1;
                }
                depth += 1;
            }
            ']' | '}' => {
                depth -= 1;
                if depth == 0 {
                    break;
                }
            }
            _ => {}
        }
    }
    count
}

fn json_str(body: &str, key: &str) -> Option<String> {
    let needle = format!("\"{key}\"");
    let mut rest = body;
    while let Some(i) = rest.find(&needle) {
        rest = &rest[i + needle.len()..];
        let after = rest.trim_start();
        let Some(after) = after.strip_prefix(':') else { continue };
        let after = after.trim_start();
        let Some(after) = after.strip_prefix('"') else { continue };
        let mut out = String::new();
        let mut chars = after.chars();
        while let Some(c) = chars.next() {
            match c {
                '"' => return Some(out),
                '\\' => {
                    if let Some(n) = chars.next() {
                        out.push(n);
                    }
                }
                c => out.push(c),
            }
        }
        return None;
    }
    None
}

fn write_worker(p: &Program, name: &str, db: Option<&str>, dir: &Path, pages: &[(String, Vec<u8>)]) -> Result<(), String> {
    let files = wasm::worker::build(p, name, db, pages);
    let w = |f: &str, b: &[u8]| std::fs::write(dir.join(f), b).map_err(|e| format!("can't write {f}: {e}"));
    w("app.wasm", &files.wasm)?;
    w("schema.js", files.schema_js.as_bytes())?;
    w("index.js", files.entry.as_bytes())?;
    w("host.js", files.host.as_bytes())?;
    w("assets.js", files.assets_js.as_bytes())?;
    // For anyone who wants to run it under Wrangler themselves. maui deploy doesn't need it.
    w("wrangler.toml", files.wrangler.as_bytes())?;
    Ok(())
}

// ---- pages and dev ----

/// The project's own pages: every file under `pages/` the app can serve, by path from there.
fn read_pages(root: &Path) -> Vec<(String, Vec<u8>)> {
    fn walk(base: &Path, dir: &Path, out: &mut Vec<(String, Vec<u8>)>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(|e| e.file_name());
        for e in entries {
            let path = e.path();
            if e.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            if path.is_dir() {
                walk(base, &path, out);
            } else if let Ok(rel) = path.strip_prefix(base) {
                let rel = rel.to_string_lossy().replace('\\', "/");
                if wasm::ui::content_type(&rel).is_some() {
                    if let Ok(bytes) = std::fs::read(&path) {
                        out.push((rel, bytes));
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    let base = root.join("pages");
    walk(&base, &base, &mut out);
    out
}

/// The project's HTML pages, as sources for `maui check`.
fn page_sources(root: &Path) -> Vec<Source> {
    read_pages(root)
        .into_iter()
        .filter(|(path, _)| path.ends_with(".html"))
        .map(|(path, bytes)| {
            let full = root.join("pages").join(&path).display().to_string();
            Source::new(full, String::from_utf8_lossy(&bytes).to_string())
        })
        .collect()
}

/// What `maui dev` serves: the Worker's files, or the check's errors as a page.
struct DevBuild {
    files: HashMap<String, (String, Vec<u8>)>,
    version: String,
}

/// Changes when any source or page changes, so the tab knows to reload.
fn dev_fingerprint(root: &Path) -> String {
    let mut files = Vec::new();
    collect(root, &mut files);
    fn pages(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else { return };
        for e in entries.flatten() {
            let p = e.path();
            if p.is_dir() {
                pages(&p, out);
            } else {
                out.push(p);
            }
        }
    }
    pages(&root.join("pages"), &mut files);
    files.sort();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for f in files {
        f.hash(&mut h);
        if let Ok(m) = std::fs::metadata(&f).and_then(|m| m.modified()) {
            m.hash(&mut h);
        }
    }
    format!("{:x}", h.finish())
}

/// The files `maui dev` serves, and `maui check` opens in a browser. `inject` goes before the page's first script.
fn page_files(project: &Project, run: &Run, inject: &str, version: &str) -> HashMap<String, (String, Vec<u8>)> {
    let p = &run.checked.program;
    let pages = read_pages(&project.root);
    let w = wasm::worker::build(p, &project_name(&project.root), None, &pages);
    let mut files = HashMap::new();
    for a in w.assets {
        let mut body = a.body;
        if a.content_type.starts_with("text/html") {
            // dev.js has to run before maui.js, so it goes before the first script, or at the end of <head>.
            let text = String::from_utf8_lossy(&body).to_string();
            let at = text.find("<script").or_else(|| text.find("</head>")).unwrap_or(0);
            body = format!("{}{inject}{}", &text[..at], &text[at..]).into_bytes();
        }
        files.insert(a.path, (a.content_type.to_string(), body));
    }
    files.insert(
        "/_maui/host.js".into(),
        ("text/javascript; charset=utf-8".into(), w.host.into_bytes()),
    );
    files.insert(
        "/_maui/dev.js".into(),
        ("text/javascript; charset=utf-8".into(), dev_js(version).into_bytes()),
    );
    files.insert("/_maui/app.wasm".into(), ("application/wasm".into(), w.wasm));
    files.insert(
        "/_maui/schema.json".into(),
        ("application/json; charset=utf-8".into(), w.schema.into_bytes()),
    );
    files
}

const DEV_INJECT: &str = "<script type=\"module\" src=\"/_maui/dev.js\"></script>\n";

fn dev_build(path: &str) -> DevBuild {
    let html = "text/html; charset=utf-8".to_string();
    let root = load(path).map(|p| p.root).unwrap_or_else(|_| PathBuf::from(path));
    let version = dev_fingerprint(&root);
    let failed = |text: String| {
        let page = format!(
            "<!doctype html>\n<html lang=\"en\">\n<head><meta charset=\"utf-8\"><title>maui check failed</title><link rel=\"stylesheet\" href=\"/maui.css\"></head>\n<body><main><h1>maui check found problems</h1><p>Fix them and this page reloads.</p><pre data-maui-check-errors>{}</pre></main>\n<script>setInterval(async()=>{{const v=await fetch('/_maui/version').then(r=>r.text()).catch(()=>null);if(v&&v!=='{version}')location.reload()}},1000)</script></body></html>\n",
            text.replace('&', "&amp;").replace('<', "&lt;")
        );
        let mut files = HashMap::new();
        files.insert("/index.html".to_string(), (html.clone(), page.into_bytes()));
        files.insert(
            "/maui.css".to_string(),
            ("text/css; charset=utf-8".to_string(), wasm::ui::MAUI_CSS.as_bytes().to_vec()),
        );
        DevBuild {
            files,
            version: version.clone(),
        }
    };
    let project = match load(path) {
        Ok(p) => p,
        Err(e) => return failed(e),
    };
    let run = match full_check(&project) {
        Ok(r) => r,
        Err(e) => return failed(e),
    };
    if run.errors() {
        let mut text = String::new();
        for d in run.checked.diags.iter().chain(run.runtime_diags.iter()) {
            text.push_str(&format!("{d}\n\n"));
        }
        if let Some(b) = &run.budget {
            text.push_str(&budget::render(&run.checked.program, b));
        }
        return failed(text);
    }
    let files = page_files(&project, &run, DEV_INJECT, &version);
    DevBuild { files, version }
}

fn dev_js(version: &str) -> String {
    format!(
        "{}\n// Reload when a source file or page changes.\nsetInterval(async () => {{\n  const v = await fetch(\"/_maui/version\").then((r) => r.text()).catch(() => null);\n  if (v && v !== \"{version}\") location.reload();\n}}, 1000);\n",
        wasm::ui::DEV_JS
    )
}

/// Answers one request from `files`. GET only: operations run in the browser tab.
fn serve_one(mut stream: std::net::TcpStream, files: &HashMap<String, (String, Vec<u8>)>, version: &str) {
    use std::io::{BufRead, BufReader, Write};
    // One request at a time, so a client that stops sending mustn't hold the server.
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));
    let mut reader = BufReader::new(&stream);
    let mut line = String::new();
    if reader.read_line(&mut line).is_err() {
        return;
    }
    loop {
        let mut h = String::new();
        if reader.read_line(&mut h).map(|n| n == 0).unwrap_or(true) || h == "\r\n" || h == "\n" {
            break;
        }
    }
    let mut parts = line.split_whitespace();
    let method = parts.next().unwrap_or("");
    let target = parts.next().unwrap_or("/");
    let path_only = target.split(['?', '#']).next().unwrap_or("/");
    let key = if path_only.ends_with('/') {
        format!("{path_only}index.html")
    } else {
        path_only.to_string()
    };
    let (status, ctype, body): (&str, String, Vec<u8>) = if key == "/_maui/version" {
        ("200 OK", "text/plain".into(), version.as_bytes().to_vec())
    } else if method != "GET" && method != "HEAD" {
        (
            "501 Not Implemented",
            "application/json".into(),
            b"{\"error\": \"under maui dev, operations run in the browser tab\", \"fix\": \"open the page in a browser, or call Maui.call in its console\"}\n".to_vec(),
        )
    } else if let Some((t, b)) = files.get(&key) {
        ("200 OK", t.clone(), b.clone())
    } else {
        (
            "404 Not Found",
            "text/plain; charset=utf-8".into(),
            format!("no page at {path_only}\n").into_bytes(),
        )
    };
    let head = format!(
        "HTTP/1.1 {status}\r\ncontent-type: {ctype}\r\ncontent-length: {}\r\ncache-control: no-store\r\nconnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes());
    if method != "HEAD" {
        let _ = stream.write_all(&body);
    }
}

const SELFTEST_JS: &str = include_str!("selftest.js");
const SELFTEST_INJECT: &str = "<script src=\"/_maui/selftest.js\"></script>\n<script type=\"module\" src=\"/_maui/dev.js\"></script>\n";
const BROWSER_NAMES: [&str; 6] = [
    "google-chrome",
    "google-chrome-stable",
    "chromium",
    "chromium-browser",
    "microsoft-edge",
    "chrome",
];
const BROWSER_APPS: [&str; 4] = [
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
    "/Applications/Chromium.app/Contents/MacOS/Chromium",
    "/Applications/Microsoft Edge.app/Contents/MacOS/Microsoft Edge",
    "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
];

/// Chrome, Chromium or Edge, on PATH first and then where installers put them.
fn find_browser() -> Option<PathBuf> {
    let path = std::env::var_os("PATH").unwrap_or_default();
    for dir in std::env::split_paths(&path) {
        for name in BROWSER_NAMES {
            let p = dir.join(name);
            if p.is_file() {
                return Some(p);
            }
        }
    }
    BROWSER_APPS.iter().map(PathBuf::from).find(|p| p.is_file())
}

enum PageRun {
    Pass(String),
    Fail(String),
    Skipped(String),
}

/// Opens the project's page in headless Chrome, served by this binary with D1 stood in by
/// localStorage, as under `maui dev`. Passes when the page loads with no script errors, the
/// presenter shows its first screen and every automatic form gets an answer.
fn browser_check(project: &Project, run: &Run) -> PageRun {
    let Some(browser) = find_browser() else {
        return PageRun::Skipped("not opened in a browser: no Chrome, Chromium or Edge found".into());
    };
    let mut files = page_files(project, run, SELFTEST_INJECT, "check");
    files.insert(
        "/_maui/selftest.js".into(),
        ("text/javascript; charset=utf-8".into(), SELFTEST_JS.as_bytes().to_vec()),
    );
    // The dev reload poll has nothing to watch here, and would keep Chrome from going quiet.
    files.insert(
        "/_maui/dev.js".into(),
        ("text/javascript; charset=utf-8".into(), wasm::ui::DEV_JS.as_bytes().to_vec()),
    );
    let listener = match std::net::TcpListener::bind(("127.0.0.1", 0)) {
        Ok(l) => l,
        Err(e) => return PageRun::Skipped(format!("not opened in a browser: {e}")),
    };
    let Ok(addr) = listener.local_addr() else {
        return PageRun::Skipped("not opened in a browser: no local port".into());
    };
    std::thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            serve_one(stream, &files, "check");
        }
    });
    let profile = std::env::temp_dir().join(format!("maui-check-{}-{}", std::process::id(), addr.port()));
    let child = Command::new(&browser)
        .args([
            "--headless",
            "--disable-gpu",
            "--no-first-run",
            "--no-default-browser-check",
            "--disable-extensions",
            "--virtual-time-budget=10000",
            "--dump-dom",
        ])
        .arg(format!("--user-data-dir={}", profile.display()))
        .arg(format!("http://{addr}/"))
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn();
    let mut child = match child {
        Ok(c) => c,
        Err(e) => return PageRun::Skipped(format!("not opened in a browser: {} would not start: {e}", browser.display())),
    };
    // Read while Chrome runs: a page bigger than the pipe would otherwise stall it.
    let drain = |pipe: Option<Box<dyn std::io::Read + Send>>| {
        std::thread::spawn(move || {
            let mut text = String::new();
            if let Some(mut p) = pipe {
                let _ = p.read_to_string(&mut text);
            }
            text
        })
    };
    let out = drain(child.stdout.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>));
    let err = drain(child.stderr.take().map(|p| Box::new(p) as Box<dyn std::io::Read + Send>));
    // Chrome gets a minute of real time; a stuck one is stopped.
    let started = std::time::Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) if started.elapsed() < std::time::Duration::from_secs(60) => std::thread::sleep(std::time::Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = std::fs::remove_dir_all(&profile);
                return PageRun::Fail("Chrome didn't finish loading the page in a minute".into());
            }
        }
    };
    let dom = out.join().unwrap_or_default();
    let stderr = err.join().unwrap_or_default();
    // A Chrome that won't run here (as root with no sandbox, say) is like having none.
    if !status.success() && dom.trim().is_empty() {
        let _ = std::fs::remove_dir_all(&profile);
        let why = stderr.lines().find(|l| !l.trim().is_empty()).unwrap_or("it exited with no output");
        return PageRun::Skipped(format!("not opened in a browser: Chrome would not run: {why}"));
    }
    let _ = std::fs::remove_dir_all(&profile);
    selftest_result(&dom)
}

/// Reads the element selftest.js left in the page Chrome printed.
fn selftest_result(dom: &str) -> PageRun {
    let Some(at) = dom.find("data-maui-selftest=\"") else {
        return PageRun::Fail("the page never ran maui.js".into());
    };
    let rest = &dom[at + "data-maui-selftest=\"".len()..];
    let verdict = rest.split('"').next().unwrap_or("");
    let text = rest
        .find('>')
        .map(|i| &rest[i + 1..])
        .and_then(|t| t.split("</pre>").next())
        .unwrap_or("")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&amp;", "&");
    match verdict {
        "pass" => PageRun::Pass(text),
        "waiting" => PageRun::Fail(format!("{text} in 10 seconds")),
        _ => PageRun::Fail(text),
    }
}

fn cmd_dev(path: &str) -> Result<bool, String> {
    use std::net::TcpListener;
    load(path)?;
    let listener = (8787..8800)
        .find_map(|port| TcpListener::bind(("127.0.0.1", port)).ok())
        .ok_or("ports 8787 to 8799 are all in use\n  fix: stop another `maui dev` and run it again")?;
    let addr = listener.local_addr().map_err(|e| e.to_string())?;
    let mut build = dev_build(path);
    println!("maui dev: http://{addr}\n  pages and operations run in the browser tab, data stays in that browser");
    println!("  it reloads when a .mz file or anything in pages/ changes. Ctrl-C stops it.");
    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let fresh = dev_fingerprint(&load(path).map(|p| p.root).unwrap_or_else(|_| PathBuf::from(path)));
        if fresh != build.version {
            println!("  change seen, checking again");
            build = dev_build(path);
        }
        serve_one(stream, &build.files, &build.version);
    }
    Ok(true)
}

// ---- new and teach ----

fn cmd_new(name: &str) -> Result<bool, String> {
    let snake: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
        .collect();
    if snake.is_empty() || !snake.chars().next().unwrap().is_ascii_alphabetic() {
        return Err(format!(
            "`{name}` can't name a project\n  fix: start the name with a letter, as in `maui new counter`"
        ));
    }
    let dir = PathBuf::from(name);
    if dir.exists() {
        return Err(format!("{name} already exists\n  fix: pick a new name, or remove the folder"));
    }
    let module = check::checker::snake_to_pascal(&snake);
    if module == "Screen" || module == "Money" {
        return Err(format!(
            "`{name}` is taken by the template\n  fix: pick another name, as in `maui new counter`"
        ));
    }
    let port = format!("{module}s");
    let fill = |t: &str| {
        t.replace("__Mod__", &module)
            .replace("__mod__", &snake)
            .replace("__Port__", &port)
            .replace("__Name__", name)
    };
    let w = |f: &Path, text: String| std::fs::write(f, text).map_err(|e| format!("can't write {}: {e}", f.display()));
    std::fs::create_dir_all(dir.join("pages")).map_err(|e| e.to_string())?;
    w(&dir.join(format!("{snake}.mz")), fill(NEW_MODULE))?;
    w(&dir.join("screen.mz"), fill(NEW_SCREEN))?;
    w(&dir.join("pages/index.html"), fill(NEW_PAGE))?;
    w(&dir.join("pages/app.css"), NEW_CSS.to_string())?;
    w(&dir.join(".gitignore"), ".maui/\n".to_string())?;
    println!(
        "created {name}/: a web app with a page, a presenter and passing examples\n  {snake}.mz         the rules: what can be stored and when the app says no\n  screen.mz          the presenter: what the page shows after each step\n  pages/index.html   the view: plain HTML that shows the screen\n\nnext:\n  cd {name}\n  maui dev       open it in your browser, no account needed\n  maui check     see the margin marks and the free plan budget\n  maui deploy    put it on Cloudflare Workers, free"
    );
    Ok(true)
}

const TEACH_START: &str = "<!-- maui reference: start. Written by `maui teach`; edits inside are replaced. -->";
const TEACH_END: &str = "<!-- maui reference: end -->";

fn cmd_teach(path: &str) -> Result<bool, String> {
    let dir = PathBuf::from(path);
    let target = ["CLAUDE.md", "AGENTS.md"]
        .iter()
        .map(|f| dir.join(f))
        .find(|p| p.exists())
        .unwrap_or_else(|| dir.join("CLAUDE.md"));
    let existing = std::fs::read_to_string(&target).unwrap_or_default();
    let block = format!("{TEACH_START}\n{}\n{TEACH_END}\n", REFERENCE.trim_end());
    let updated = match (existing.find(TEACH_START), existing.find(TEACH_END)) {
        (Some(a), Some(b)) if b > a => format!(
            "{}{block}{}",
            &existing[..a],
            existing[b + TEACH_END.len()..].trim_start_matches('\n')
        ),
        _ if existing.is_empty() => block,
        _ => format!("{}\n\n{block}", existing.trim_end()),
    };
    std::fs::write(&target, updated).map_err(|e| format!("can't write {}: {e}", target.display()))?;
    println!(
        "wrote the Maui reference into {}\nyour agent has the whole language on one page now; `maui check` will tell it what it got wrong",
        target.display()
    );
    Ok(true)
}
