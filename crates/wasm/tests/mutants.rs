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
    let acct = ex("account.mz").replace(
        "Ledger.save account with balance: account.balance - amount",
        "Ledger.save account with balance: account.balance - amount - 1",
    );
    let out = run(&[("account.mz", acct), ("money.mz", ex("money.mz"))]);
    let all = out.join("\n");
    assert!(all.contains("this example breaks an `ensures` of withdraw"), "{all}");
    assert!(all.contains("= with account = Account with"), "{all}");
    assert!(all.lines().any(|l| l.trim_start().starts_with("= fix: fix the body")), "{all}");
}

#[test]
fn missing_requires_fails_rejected_example() {
    let acct = ex("account.mz")
        .replace("  requires account.status == open because \"the account is frozen\"\n", "")
        .replace("then rejected because \"the account is frozen\"", "then rejected");
    let out = run(&[("account.mz", acct), ("money.mz", ex("money.mz"))]);
    let all = out.join("\n");
    assert!(
        all.contains("example expects rejected, but this input meets every `requires`"),
        "{all}"
    );
    assert!(all.contains("fix: add a `requires` line that rules it out"), "{all}");
}

#[test]
fn ensures_broken_by_generated_input() {
    let money = ex("money.mz").replace("    money / count\n", "    money / count + 1\n");
    let out = run(&[("money.mz", money)]);
    let all = out.join("\n");
    assert!(
        all.contains("breaks an `ensures` of share") || all.contains("a generated input breaks this `ensures`"),
        "{all}"
    );
    assert!(all.contains("= with money = "), "{all}");
}

#[test]
fn division_by_zero_is_reported() {
    let money = ex("money.mz").replace("  requires count > 0\n", "  requires count >= 0\n").replace(
        "  example nobody to share with\n    given count == 0\n    share of: money, among: count\n    then rejected\n",
        "",
    );
    let out = run(&[("money.mz", money)]);
    let all = out.join("\n");
    assert!(
        all.contains("share divides by zero on an input that meets every `requires`"),
        "{all}"
    );
    assert!(all.contains("fix: add a `requires` line that rules out a zero divisor"), "{all}");
}

const ACC: &str = "module Acc
  owns Acc
    id       Id
    balance  Int
  port Ledger
    query find id
      returns Acc or none
    command save acc

command deposit amount is Int, to: acc
  writes Ledger
  requires amount > 0
  ensures  acc.balance == before.balance + amount
  does
    Ledger.save acc with balance: acc.balance + amount
";

fn fuel_of(file: &str, text: &str, op_name: &str) -> u64 {
    let c = check::check_sources(vec![Source::new(file, text)]);
    assert!(!c.has_errors(), "{:?}", c.diags.iter().map(|d| d.to_string()).collect::<Vec<_>>());
    let bytes = wasm::compile(&c.program, true);
    let mut r = wasm::Runner::new(&c.program, &bytes).unwrap();
    let op = c.program.ops.iter().position(|o| o.name == op_name).unwrap();
    r.check_op(op).max_fuel
}

#[test]
fn a_save_made_by_a_called_command_is_the_after_value() {
    // tip claims the balance is unchanged, but the deposit it calls adds 5.
    let text = format!(
        "{ACC}
command tip acc
  ensures acc.balance == before.balance
  does
    deposit 5, to: acc
"
    );
    let all = run(&[("acc.mz", text)]).join("\n");
    assert!(all.contains("a generated input breaks this `ensures`"), "{all}");
}

#[test]
fn a_called_command_save_counts_toward_saving_once() {
    let text = format!(
        "{ACC}
command double acc
  writes Ledger
  does
    deposit 5, to: acc
    Ledger.save acc with balance: acc.balance + 1
"
    );
    let all = run(&[("acc.mz", text)]).join("\n");
    assert!(
        all.contains("command double can save 2 times; a command saves at most once"),
        "{all}"
    );
}

#[test]
fn numbers_named_in_the_contract_are_tried() {
    // The bug only shows at 1234, a number no fixed list of test values contains.
    let text = format!(
        "{ACC}
command bump acc
  writes Ledger
  ensures acc.balance == before.balance + 1
  does
    when acc.balance == 1234
      Ledger.save acc with balance: acc.balance + 2
    otherwise
      Ledger.save acc with balance: acc.balance + 1
"
    );
    let all = run(&[("acc.mz", text)]).join("\n");
    assert!(all.contains("a generated input breaks this `ensures`"), "{all}");
    assert!(all.contains("balance: 1234"), "{all}");
}

#[test]
fn large_numbers_are_tried() {
    let text = ACC.replace("  requires amount > 0\n", "  requires amount > 2500\n").replace(
        "Ledger.save acc with balance: acc.balance + amount",
        "Ledger.save acc with balance: acc.balance",
    );
    let all = run(&[("acc.mz", text)]).join("\n");
    assert!(all.contains("a generated input breaks this `ensures`"), "{all}");
}

#[test]
fn a_contract_no_input_can_meet_is_an_error() {
    let text = ACC.replace("  requires amount > 0\n", "  requires amount > 0\n  requires amount < 0\n");
    let all = run(&[("acc.mz", text)]).join("\n");
    assert!(
        all.contains("no generated input meets every `requires` of deposit, so nothing was tested"),
        "{all}"
    );
    assert!(
        all.contains("= fix: check the `requires` lines can all be true at once, or loosen one"),
        "{all}"
    );
}

#[test]
fn list_cost_is_scaled_to_the_stated_maximum() {
    let small = "module Big
  owns Big
    id     Id
    items  List of Int up to 100

query total big
  returns Int
  does
    sum of item * item for each item in big.items
";
    let large = small.replace("up to 100\n", "up to 1000000\n");
    let (s, l) = (fuel_of("big.mz", small, "total"), fuel_of("big.mz", &large, "total"));
    assert!(l > s * 5000, "a list 10,000 times longer should cost far more: {s} vs {l}");
}

#[test]
fn rejected_for_the_wrong_reason_fails() {
    // Swap the reasons: the frozen-account example now claims the amount was the problem.
    let acct = ex("account.mz")
        .replace(
            "  requires amount > 0\n  requires account.status",
            "  requires amount > 0 because \"nothing to deposit\"\n  requires account.status",
        )
        .replace(
            "then rejected because \"the account is frozen\"",
            "then rejected because \"nothing to deposit\"",
        );
    let out = run(&[("account.mz", acct), ("money.mz", ex("money.mz"))]);
    let all = out.join("\n");
    assert!(
        all.contains("example expects rejected because \"nothing to deposit\", but it was rejected because \"the account is frozen\""),
        "{all}"
    );
    assert!(
        all.lines()
            .last()
            .unwrap_or("")
            .contains("fix: change the `given` lines so the `requires` that says \"nothing to deposit\" is the one that fails"),
        "{all}"
    );
}

#[test]
fn rejected_for_the_right_reason_passes() {
    let out = run(&[("account.mz", ex("account.mz")), ("money.mz", ex("money.mz"))]);
    assert!(out.is_empty(), "{}", out.join("\n"));
}

#[test]
fn a_reasoned_example_still_fails_when_an_input_gets_through() {
    // Without the frozen `given`, open accounts take the deposit, so the example must fail.
    let acct = ex("account.mz").replace("    given account.status == frozen\n", "");
    let out = run(&[("account.mz", acct), ("money.mz", ex("money.mz"))]);
    let all = out.join("\n");
    assert!(
        all.contains("example expects rejected, but this input meets every `requires`"),
        "{all}"
    );
}

#[test]
fn a_rejection_inside_names_the_inner_rule() {
    // Drop send's own check, so withdraw turns the call away from inside.
    let transfer = ex("transfer.mz")
        .replace(
            "  requires Account.can_withdraw transfer.amount, from: source because \"the source account can't cover it\"\n",
            "",
        )
        .replace(
            "  example not enough money\n    given transfer.amount == 500\n    given source.balance == 100\n    send transfer, from: source, to: target\n    then rejected because \"the source account can't cover it\"\n",
            "",
        );
    let out = run(&[
        ("transfer.mz", transfer),
        ("account.mz", ex("account.mz")),
        ("money.mz", ex("money.mz")),
    ]);
    let all = out.join("\n");
    assert!(
        all.contains("send was rejected inside by withdraw: there is not enough money, though every `requires` of send held"),
        "{all}"
    );
    assert!(
        all.contains("fix: add the inner call's `requires` to this operation's `requires`"),
        "{all}"
    );
}
