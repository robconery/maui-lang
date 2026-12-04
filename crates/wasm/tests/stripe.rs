//! examples/webhook.mz against the body Stripe actually sends. Runs the generated host.js
//! and app.wasm with Node's built-in SQLite standing in for D1, as storage.rs does, and is
//! skipped where Node 22.5 or newer isn't installed.

use syntax::Source;

const HARNESS: &str = r#"
import { DatabaseSync } from "node:sqlite";
import { readFileSync } from "node:fs";
import { createHost } from "./host.js";
const dir = new URL(".", import.meta.url);
const schema = JSON.parse(readFileSync(new URL("schema.json", dir), "utf8"));
const wasm = await WebAssembly.compile(readFileSync(new URL("app.wasm", dir)));
const sqlite = new DatabaseSync(":memory:");
function statement(sql, args = []) {
  const s = sqlite.prepare(sql);
  return {
    sql,
    bind: (...a) => statement(sql, a),
    async first() { return s.get(...args) ?? null; },
    async all() { return { results: s.all(...args) }; },
    exec() { return sql.startsWith("SELECT") ? { results: s.all(...args) } : s.run(...args); },
    async run() { return s.run(...args); },
  };
}
const DB = {
  prepare: (sql) => statement(sql),
  async batch(stmts) {
    sqlite.exec("BEGIN");
    try {
      const out = stmts.map((s) => s.exec());
      sqlite.exec("COMMIT");
      return out;
    } catch (e) {
      sqlite.exec("ROLLBACK");
      throw e;
    }
  },
};
const host = createHost(wasm, schema);
async function post(path, body) {
  const res = await host.fetch(new Request("http://app" + path, { method: "POST", body: JSON.stringify(body) }), { DB });
  const out = await res.json();
  console.log(res.status, JSON.stringify(out.result ?? out.reason ?? out.error ?? (out.ok ? "ok" : null)));
}
// Trimmed from a real checkout.session.completed event: the fields Payload names, plus some it doesn't.
const session = (id, extra) => ({
  id, object: "checkout.session", mode: "payment", livemode: false,
  amount_subtotal: 2500, amount_total: 2500, currency: "usd", payment_status: "paid", status: "complete",
  customer_details: { email: "kim@example.com", name: "Kim", address: { country: "US" } },
  metadata: {}, ...extra,
});
const event = (id, type, object) => ({ id, object: "event", api_version: "2025-11-17", created: 1764892800, type, data: { object } });
await post("/webhook/receive", event("evt_1", "checkout.session.completed", session("cs_test_a1")));
await post("/order/lookup", { id: "cs_test_a1" });
// Stripe sends the same event again when it didn't see a 2xx answer.
await post("/webhook/receive", event("evt_1", "checkout.session.completed", session("cs_test_a1", { amount_total: 9999 })));
await post("/order/lookup", { id: "cs_test_a1" });
// A checkout that isn't paid yet is answered 200 and not recorded.
await post("/webhook/receive", event("evt_2", "checkout.session.completed", session("cs_test_a2", { payment_status: "unpaid" })));
await post("/order/lookup", { id: "cs_test_a2" });
// The money for a delayed payment method arrives in a later event with the same shape.
await post("/webhook/receive", event("evt_5", "checkout.session.async_payment_succeeded", session("cs_test_a2")));
await post("/order/lookup", { id: "cs_test_a2" });
// customer_details can be null.
await post("/webhook/receive", event("evt_3", "checkout.session.completed", session("cs_test_a3", { customer_details: null })));
await post("/order/lookup", { id: "cs_test_a3" });
// Another event type has another shape under data.object, so the Worker answers 400 and Stripe retries it.
// The message names the parameter, payload, not the JSON key, data.
await post("/webhook/receive", event("evt_4", "customer.created", { id: "cus_1", object: "customer", email: "kim@example.com" }));
console.log(JSON.stringify(sqlite.prepare(`SELECT "id", "event", "amount" FROM "Orders" ORDER BY "id"`).all()));
"#;

fn node_with_sqlite() -> bool {
    std::process::Command::new("node")
        .args(["-e", "require('node:sqlite')"])
        .output()
        .is_ok_and(|o| o.status.success())
}

#[test]
fn the_stripe_webhook_example_takes_stripes_body() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../examples");
    let srcs = ["money.mz", "order.mz", "webhook.mz"]
        .iter()
        .map(|f| {
            let p = format!("{dir}/{f}");
            Source::new(p.clone(), std::fs::read_to_string(&p).unwrap())
        })
        .collect();
    let c = check::check_sources(srcs);
    let errs: Vec<String> = c.diags.iter().map(|d| d.to_string()).collect();
    assert!(!c.has_errors(), "{}", errs.join("\n\n"));
    if !node_with_sqlite() {
        eprintln!("no Node with node:sqlite; skipped");
        return;
    }
    let files = wasm::worker::build(&c.program, "stripe", None, &[]);
    let out_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/stripe-test");
    std::fs::create_dir_all(&out_dir).unwrap();
    std::fs::write(out_dir.join("app.wasm"), &files.wasm).unwrap();
    std::fs::write(out_dir.join("schema.json"), &files.schema).unwrap();
    std::fs::write(out_dir.join("host.js"), &files.host).unwrap();
    std::fs::write(out_dir.join("harness.mjs"), HARNESS).unwrap();
    let out = std::process::Command::new("node")
        .arg("--no-warnings")
        .arg(out_dir.join("harness.mjs"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stdout}\n{stderr}");
    let order = r#"{"id":"cs_test_a1","event":"evt_1","email":"kim@example.com","amount":2500,"currency":"usd","status":"paid"}"#;
    let expected = [
        r#"200 "ok""#.to_string(),
        format!("200 {order}"),
        r#"200 "ok""#.to_string(),
        format!("200 {order}"),
        r#"200 "ok""#.to_string(),
        "200 null".to_string(),
        r#"200 "ok""#.to_string(),
        r#"200 {"id":"cs_test_a2","event":"evt_5","email":"kim@example.com","amount":2500,"currency":"usd","status":"paid"}"#.to_string(),
        r#"200 "ok""#.to_string(),
        r#"200 {"id":"cs_test_a3","event":"evt_3","email":"","amount":2500,"currency":"usd","status":"paid"}"#.to_string(),
        r#"400 "payload.object.amount_total is missing""#.to_string(),
        r#"[{"id":"cs_test_a1","event":"evt_1","amount":2500},{"id":"cs_test_a2","event":"evt_5","amount":2500},{"id":"cs_test_a3","event":"evt_3","amount":2500}]"#.to_string(),
    ];
    let got: Vec<&str> = stdout.lines().collect();
    assert_eq!(got, expected, "{stderr}");
}
