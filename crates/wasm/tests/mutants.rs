use syntax::Source;

fn run(files: &[(&str, String)]) -> Vec<String> {
    let srcs = files.iter().map(|(n, t)| Source::new(*n, t.clone())).collect();
    let c = check::check_sources(srcs);
    let errs: Vec<String> = c.diags.iter().filter(|d| d.is_error()).map(|d| d.to_string()).collect();
    if !errs.is_empty() {
        return errs;
    }
    let bytes = wasm::compile(&c.program, true);
    let mut r = wasm::Runner::new(&c.program, &bytes).unwrap();
    (0..c.program.ops.len())
        .flat_map(|op| r.check_op(op).diags)
        .map(|d| d.to_string())
        .collect()
}

fn ex(name: &str) -> String {
    std::fs::read_to_string(format!("{}/../../examples/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
}

#[test]
fn wrong_body_fails_example_and_ensures() {
    let acct = ex("account.x").replace(
        "Ledger.save account with balance: account.balance - amount",
        "Ledger.save account with balance: account.balance - amount - 1",
    );
    let out = run(&[("account.x", acct), ("money.x", ex("money.x"))]);
    let all = out.join("\n");
    assert!(all.contains("this example breaks an `ensures` of withdraw"), "{all}");
    assert!(all.contains("= with account = Account with"), "{all}");
    assert!(all.lines().any(|l| l.trim_start().starts_with("= fix: fix the body")), "{all}");
}

#[test]
fn missing_requires_fails_rejected_example() {
    let acct = ex("account.x").replace("  requires account.status == open\n", "");
    let out = run(&[("account.x", acct), ("money.x", ex("money.x"))]);
    let all = out.join("\n");
    assert!(
        all.contains("example expects rejected, but this input meets every `requires`"),
        "{all}"
    );
    assert!(all.contains("fix: add a `requires` line that rules it out"), "{all}");
}

#[test]
fn ensures_broken_by_generated_input() {
    let money = ex("money.x").replace("    money / count\n", "    money / count + 1\n");
    let out = run(&[("money.x", money)]);
    let all = out.join("\n");
    assert!(
        all.contains("breaks an `ensures` of share") || all.contains("a generated input breaks this `ensures`"),
        "{all}"
    );
    assert!(all.contains("= with money = "), "{all}");
}

#[test]
fn division_by_zero_is_reported() {
    let money = ex("money.x").replace("  requires count > 0\n", "  requires count >= 0\n").replace(
        "  example nobody to share with\n    given count == 0\n    share of: money, among: count\n    then rejected\n",
        "",
    );
    let out = run(&[("money.x", money)]);
    let all = out.join("\n");
    assert!(
        all.contains("share divides by zero on an input that meets every `requires`"),
        "{all}"
    );
    assert!(all.contains("fix: add a `requires` line that rules out a zero divisor"), "{all}");
}
