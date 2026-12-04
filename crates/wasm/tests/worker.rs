//! The generated Worker files for the examples. The test also leaves them in
//! target/worker-examples, so anyone with Wrangler can also run them under `wrangler dev`.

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
    let files = wasm::worker::build(&c.program, "examples", None, &[]);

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
    assert!(files.host.contains("reason: reasonFor(rejected)"));
    // The replay bound comes from the counted reads, not a fixed number.
    assert!(files.host.contains("const maxAttempts = 2 * op.reads + 1;"));
    assert!(wasmparser_magic(&files.wasm));

    // The Worker serves a generated page with a form for every operation, and the files a
    // presenter needs to run in the browser tab.
    let paths: Vec<&str> = files.assets.iter().map(|a| a.path.as_str()).collect();
    for p in [
        "/index.html",
        "/_maui/index.html",
        "/maui.js",
        "/maui.css",
        "/_maui/host.js",
        "/_maui/schema.json",
        "/_maui/app.wasm",
    ] {
        assert!(paths.contains(&p), "{p} in {paths:?}");
    }
    let page = String::from_utf8(files.assets.iter().find(|a| a.path == "/index.html").unwrap().body.clone()).unwrap();
    assert!(page.contains(r#"<form id="account-withdraw" class="maui-op" data-maui="account/withdraw" data-maui-kind="command""#));
    assert!(page.contains(r#"<li data-maui-rule>there is not enough money</li>"#));
    assert!(page.contains(r#"name="account.balance" data-maui-param="account.balance" data-maui-type="int""#));
    assert!(files.assets_js.contains(r#""/_maui/app.wasm": ["application/wasm", "AGFzbQ"#));
    assert!(files.assets_js.contains(r#", "base64"],"#));
    assert!(files.entry.contains("export default createHost(wasmModule, schema, assets);"));
    // With Access turned on and its two values set, the host checks every request's token.
    // tests/access.rs runs the check itself in headless Chrome.
    assert!(files
        .host
        .contains(r#"if (!env || !env.POLICY_AUD || !env.TEAM_DOMAIN) return "";"#));
    assert!(files
        .host
        .contains("if (!(ok && aud.includes(env.POLICY_AUD) && claims.exp * 1000 > Date.now())) return null;"));
    // Only `maui dev` passes a store and a signed-in email; the Worker's entry never does.
    assert!(files.entry.contains("createHost(wasmModule, schema, assets);"));

    // A project's own page replaces the generated index; the generated one stays at /_maui/.
    let mine = wasm::worker::build(&c.program, "examples", None, &[("index.html".into(), b"<p>mine</p>".to_vec())]);
    let index = mine.assets.iter().find(|a| a.path == "/index.html").unwrap();
    assert_eq!(index.body, b"<p>mine</p>");
    assert!(mine.assets.iter().any(|a| a.path == "/_maui/index.html"));

    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/worker-examples");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("app.wasm"), &files.wasm).unwrap();
    std::fs::write(out.join("schema.js"), &files.schema_js).unwrap();
    std::fs::write(out.join("index.js"), &files.entry).unwrap();
    std::fs::write(out.join("host.js"), &files.host).unwrap();
    std::fs::write(out.join("assets.js"), &files.assets_js).unwrap();
    std::fs::write(out.join("wrangler.toml"), &files.wrangler).unwrap();
}

fn wasmparser_magic(b: &[u8]) -> bool {
    b.starts_with(b"\0asm")
}
