use syntax::Source;

fn load() -> check::Checked {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let mut srcs = Vec::new();
    let mut paths: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    paths.sort();
    for p in paths {
        if p.extension().and_then(|x| x.to_str()) == Some("mz") {
            srcs.push(Source::new(p.display().to_string(), std::fs::read_to_string(&p).unwrap()));
        }
    }
    check::check_sources(srcs)
}

#[test]
fn examples_pass_as_compiled_wasm() {
    let c = load();
    assert!(!c.has_errors());
    let bytes = wasm::compile(&c.program, true);
    let mut r = wasm::Runner::new(&c.program, &bytes).expect("load");
    let mut failures = Vec::new();
    for op in 0..c.program.ops.len() {
        let rep = r.check_op(op);
        let name = c.program.ops[op].export_name(&c.program.mods);
        println!(
            "{name}: examples {:?} generated {} fuel {}",
            rep.examples, rep.generated, rep.max_fuel
        );
        for d in rep.diags {
            failures.push(d.to_string());
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

#[test]
fn production_build_loads() {
    let c = load();
    let bytes = wasm::compile(&c.program, false);
    wasmtime::Module::new(&wasmtime::Engine::default(), &bytes).expect("valid module");
}
