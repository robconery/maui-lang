//! The generated Worker files for the examples. The test also leaves them in
//! target/worker-examples, so they can be run locally with `npx wrangler dev`.

use syntax::Source;

#[test]
fn worker_files_for_the_examples() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let mut srcs = Vec::new();
    for e in std::fs::read_dir(dir).unwrap() {
        let p = e.unwrap().path();
        if p.extension().and_then(|x| x.to_str()) == Some("mz") {
            srcs.push(Source::new(p.display().to_string(), std::fs::read_to_string(&p).unwrap()));
        }
    }
    let c = check::check_sources(srcs);
    assert!(!c.has_errors());
    let files = wasm::worker::build(&c.program, "examples", None);

    // Commands load their owned value from storage by key before the call.
    let schema = &files.schema;
    let withdraw = schema
        .lines()
        .find(|l| l.contains(r#""export":"Account.withdraw""#))
        .expect("withdraw in schema");
    assert!(
        withdraw.contains(r#""load":[{"param":1,"table":"Ledger","key":"id"}]"#),
        "{withdraw}"
    );
    assert!(withdraw.contains(r#""reads":1"#), "{withdraw}");
    // A rejected call reports its `requires` reason, or the line itself when it has none.
    assert!(withdraw.contains(r#""requires":["there is not enough money"]"#), "{withdraw}");
    let deposit = schema.lines().find(|l| l.contains(r#""export":"Account.deposit""#)).unwrap();
    assert!(
        deposit.contains(r#""requires":["`requires amount > 0` did not hold","the account is frozen"]"#),
        "{deposit}"
    );
    assert!(files.entry.contains("reason: reasonFor(rejected)"));
    // The replay bound comes from the counted reads, not a fixed number.
    assert!(files.entry.contains("const maxAttempts = op.reads + 1;"));
    assert!(wasmparser_magic(&files.wasm));

    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/worker-examples");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("app.wasm"), &files.wasm).unwrap();
    std::fs::write(out.join("schema.json"), &files.schema).unwrap();
    std::fs::write(out.join("index.js"), &files.entry).unwrap();
    std::fs::write(out.join("wrangler.toml"), &files.wrangler).unwrap();
}

fn wasmparser_magic(b: &[u8]) -> bool {
    b.starts_with(b"\0asm")
}
