//! The generated host against real SQLite: lookups by field, list queries, delete, new
//! columns for new fields, unique fields, and the guard that stops two requests from
//! overwriting each other.
//!
//! D1 is SQLite. This test stands D1 in with Node's built-in SQLite and runs the Worker's own
//! host.js and app.wasm in it. Node is used only here, to run the host, and the test is
//! skipped where Node 22.5 or newer isn't installed. Nothing a Maui user runs needs Node.

use syntax::Source;

const MEMBER: &str = "module Member
  owns Member
    id      Id
    email   Text
    status  active | left
    visits  Int
  port Members
    query find id
      returns Member or none
    query by_email email
      returns Member or none
    query in_state status
      returns List of Member up to 20
    command save member
    command delete member

query lookup email is Text
  returns Member or none
  reads Members
  does
    Members.by_email email

query with_status status is active | left
  returns List of Member up to 20
  reads Members
  does
    Members.in_state status

command join member
  reads Members
  writes Members
  requires Members.find member.id == none because \"that member already joined\"
  requires member.visits == 0
  example
    given Members.find member.id == none
    given member.visits == 0
    join member
    then member.visits == 0
  does
    Members.save member

command visit member
  writes Members
  requires member.status == active because \"that member has left\"
  ensures  member.visits == before.visits + 1
  example
    given member.status == active
    given member.visits == 1
    visit member
    then member.visits == 2
  does
    Members.save member with visits: member.visits + 1

command leave member
  writes Members
  example
    leave member
    then member == member
  does
    Members.delete member
";

const HARNESS: &str = r#"
import { DatabaseSync } from "node:sqlite";
import { readFileSync } from "node:fs";
import { createHost } from "./host.js";

const dir = new URL(".", import.meta.url);
const schema = JSON.parse(readFileSync(new URL("schema.json", dir), "utf8"));
const wasm = await WebAssembly.compile(readFileSync(new URL("app.wasm", dir)));
const sqlite = new DatabaseSync(":memory:");

// A table made before `visits` was a field, holding one row.
sqlite.exec(`CREATE TABLE "Members" ("id" TEXT PRIMARY KEY, "email" TEXT, "status" TEXT, "_version" INTEGER NOT NULL)`);
sqlite.exec(`INSERT INTO "Members" VALUES ('old', 'old@example.com', 'active', 1)`);

// D1's API over SQLite. A batch is one transaction, as on D1.
let beforeBatch = null;
function statement(sql, args = []) {
  const s = sqlite.prepare(sql);
  return {
    bind: (...a) => statement(sql, a),
    async first() { return s.get(...args) ?? null; },
    async all() { return { results: s.all(...args) }; },
    run() { return s.run(...args); },
  };
}
const DB = {
  prepare: (sql) => statement(sql),
  async batch(stmts) {
    if (beforeBatch) { const f = beforeBatch; beforeBatch = null; f(); }
    sqlite.exec("BEGIN");
    try {
      const out = stmts.map((s) => s.run());
      sqlite.exec("COMMIT");
      return out;
    } catch (e) {
      sqlite.exec("ROLLBACK");
      throw new Error("D1_ERROR: " + e.message);
    }
  },
};

const host = createHost(wasm, schema);
async function call(path, body) {
  const res = await host.fetch(new Request("http://app" + path, { method: "POST", body: JSON.stringify(body) }), { DB });
  const out = await res.json();
  console.log(res.status, JSON.stringify(out.result ?? out.member ?? out.reason ?? out.error ?? null));
}
const rob = { id: "rob", email: "rob@example.com", status: "active", visits: 0 };
await call("/member/lookup", { email: "old@example.com" });
await call("/member/join", { member: rob });
await call("/member/join", { member: rob });
await call("/member/join", { member: { ...rob, id: "kim" } });
await call("/member/visit", { member: { id: "rob" } });
await call("/member/visit", { member: { id: "rob" } });
await call("/member/lookup", { email: "rob@example.com" });
await call("/member/with_status", { status: "active" });
// Another request saves rob between this one's read and its write.
beforeBatch = () => sqlite.exec(`UPDATE "Members" SET "_version" = "_version" + 1 WHERE "id" = 'rob'`);
await call("/member/visit", { member: { id: "rob" } });
await call("/member/visit", { member: { id: "rob" } });
await call("/member/leave", { member: { id: "rob" } });
await call("/member/lookup", { email: "rob@example.com" });
console.log(JSON.stringify(sqlite.prepare(`SELECT "id", "visits", "_version" FROM "Members" ORDER BY "id"`).all()));
"#;

fn node_with_sqlite() -> bool {
    std::process::Command::new("node")
        .args(["-e", "require('node:sqlite')"])
        .output()
        .is_ok_and(|o| o.status.success())
}

#[test]
fn the_host_against_sqlite() {
    let c = check::check_sources(vec![Source::new("member.mz", MEMBER)]);
    let errs: Vec<String> = c.diags.iter().map(|d| d.to_string()).collect();
    assert!(!c.has_errors(), "{}", errs.join("\n\n"));
    if !node_with_sqlite() {
        eprintln!("no Node with node:sqlite; skipped");
        return;
    }
    let files = wasm::worker::build(&c.program, "member", None, &[]);
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../target/storage-test");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("app.wasm"), &files.wasm).unwrap();
    std::fs::write(dir.join("schema.json"), &files.schema).unwrap();
    std::fs::write(dir.join("host.js"), &files.host).unwrap();
    std::fs::write(dir.join("harness.mjs"), HARNESS).unwrap();
    let out = std::process::Command::new("node")
        .arg("--no-warnings")
        .arg(dir.join("harness.mjs"))
        .output()
        .unwrap();
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stdout}\n{stderr}");
    let expected = [
        // The row stored before `visits` existed reads it as 0.
        r#"200 {"id":"old","email":"old@example.com","status":"active","visits":0}"#,
        r#"200 {"id":"rob","email":"rob@example.com","status":"active","visits":0}"#,
        r#"422 "that member already joined""#,
        r#"422 "another Member already has this email""#,
        r#"200 {"id":"rob","email":"rob@example.com","status":"active","visits":1}"#,
        r#"200 {"id":"rob","email":"rob@example.com","status":"active","visits":2}"#,
        r#"200 {"id":"rob","email":"rob@example.com","status":"active","visits":2}"#,
        r#"200 [{"id":"old","email":"old@example.com","status":"active","visits":0},{"id":"rob","email":"rob@example.com","status":"active","visits":2}]"#,
        r#"409 "someone else changed this at the same moment, so nothing was saved""#,
        r#"200 {"id":"rob","email":"rob@example.com","status":"active","visits":3}"#,
        r#"200 {"id":"rob","email":"rob@example.com","status":"active","visits":3}"#,
        r#"200 null"#,
        r#"[{"id":"old","visits":null,"_version":1}]"#,
    ];
    let got: Vec<&str> = stdout.lines().collect();
    assert_eq!(got, expected, "{stderr}");
}
