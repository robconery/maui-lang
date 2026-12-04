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

const USAGE: &str = "  ▲   ▲
 ( -ᴥ- )   maui: a language for agents, read by people
           named for a French bulldog who approves of very little

  maui new NAME        create a project that already deploys
  maui check [PATH]    parse, run every check, print the margin marks and the budget
  maui read FILE       show a module with its margin marks
  maui deploy [PATH]   compile and deploy to Cloudflare Workers
  maui teach [PATH]    write the language reference into the agent's instructions file
  maui ship MESSAGE    record a change (not built yet)

Start with `maui new hello`, then `maui check` inside it.
";

const COMMANDS: [&str; 6] = ["new", "check", "read", "deploy", "teach", "ship"];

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
    let lim = limits(&project.root)?;
    let worker = wasm::worker::build(p, "app", None);
    let worker_bytes = (worker.wasm.len() + worker.entry.len() + worker.schema.len()) as u64;
    let memory_bytes = runner.memory_bytes();
    let report = budget::report(
        p,
        &lim,
        &Measured {
            fuel,
            memory_bytes,
            worker_bytes,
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
                "Maui approves."
            } else {
                "Maui approves, mostly."
            }
        );
    }
    Ok(!run.errors())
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
    let name = project_name(&project.root);
    let dir = project.root.join(".maui").join("worker");
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let id_file = project.root.join(".maui").join("d1-id");
    let db_id = std::fs::read_to_string(&id_file).ok().map(|s| s.trim().to_string());
    write_worker(p, &name, db_id.as_deref(), &dir)?;
    println!("built the Worker in {}", dir.display());
    let Some(token) = keychain_token() else {
        return Err(format!(
            "no Cloudflare API token in the keychain\n  the Worker is built; try it locally with `npx wrangler dev` in {}\n  fix: run `security add-generic-password -s maui -a cloudflare -w` and paste a token with Workers and D1 edit rights",
            dir.display()
        ));
    };
    let needs_db = p.port_ops.iter().any(|po| po.port_kind == check::ir::PortKind::Storage);
    if needs_db && db_id.is_none() {
        let out = wrangler(&dir, &token, &["d1", "create", &name])?;
        let id = out
            .lines()
            .find_map(|l| l.split_once("database_id").map(|(_, r)| r.trim_matches(|c: char| c == ' ' || c == '=' || c == '"' || c == ':' || c == ',').to_string()))
            .ok_or_else(|| format!("could not read the new D1 database id from wrangler\n{out}\n  fix: create it with `npx wrangler d1 create {name}` and put its id in {}", id_file.display()))?;
        std::fs::write(&id_file, &id).map_err(|e| e.to_string())?;
        write_worker(p, &name, Some(&id), &dir)?;
    }
    let out = wrangler(&dir, &token, &["deploy"])?;
    let url = out
        .split_whitespace()
        .find(|w| w.starts_with("https://") && w.contains("workers.dev"))
        .unwrap_or("(see wrangler output above)");
    println!("\nlive at {url}\nMaui is on the internet now, for free.\n");
    if let Some(b) = &run.budget {
        print!("{}", budget::render(p, b));
    }
    Ok(true)
}

fn write_worker(p: &Program, name: &str, db: Option<&str>, dir: &Path) -> Result<(), String> {
    let files = wasm::worker::build(p, name, db);
    let w = |f: &str, b: &[u8]| std::fs::write(dir.join(f), b).map_err(|e| format!("can't write {f}: {e}"));
    w("app.wasm", &files.wasm)?;
    w("schema.json", files.schema.as_bytes())?;
    w("index.js", files.entry.as_bytes())?;
    w("wrangler.toml", files.wrangler.as_bytes())?;
    Ok(())
}

fn wrangler(dir: &Path, token: &str, args: &[&str]) -> Result<String, String> {
    let out = Command::new("npx")
        .arg("--yes")
        .arg("wrangler")
        .args(args)
        .current_dir(dir)
        .env("CLOUDFLARE_API_TOKEN", token)
        .output()
        .map_err(|e| format!("could not run wrangler: {e}\n  fix: install Node.js, which provides npx"))?;
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    print!("{text}");
    if !out.status.success() {
        return Err(format!("wrangler {} failed\n  fix: read the wrangler output above", args.join(" ")));
    }
    Ok(text)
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
    let port = format!("{module}s");
    let text = format!(
        "module {module}
  owns {module}
    id     Id
    count  Int
  port {port}
    query find id
      returns {module} or none
    command save {snake}

query lookup id
  returns {module} or none
  reads {port}
  expects 1000 a day
  does
    {port}.find id

command add amount is Int, to: {snake}
  writes {port}
  expects 1000 a day
  requires amount > 0
  ensures  {snake}.count == before.count + amount
  example
    given {snake}.count == 1
    add 2, to: {snake}
    then {snake}.count == 3
  example nothing to add
    add 0, to: {snake}
    then rejected
  does
    {port}.save {snake} with count: {snake}.count + amount
"
    );
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(format!("{snake}.mz")), text).map_err(|e| e.to_string())?;
    std::fs::write(dir.join(".gitignore"), ".maui/\n").map_err(|e| e.to_string())?;
    println!(
        "created {name}/{snake}.mz: one module, two examples, all passing\n\nnext:\n  cd {name}\n  maui check     see the margin marks and the free plan budget\n  maui deploy    put it on Cloudflare Workers"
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
