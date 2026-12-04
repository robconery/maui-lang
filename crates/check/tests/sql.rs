//! The SQL behind storage ports: the injection check, and the statements run in real SQLite.

use check::sql::{self, verify};
use syntax::Source;

const SIGNUP: &str = "module Signup
  owns Signup
    id      Id
    email   Text
    status  pending | confirmed
    tags    List of Text up to 3
  port Signups
    query find id
      returns Signup or none
    query by_email email
      returns Signup or none
    query in_state status
      returns List of Signup up to 20
    query everyone
      returns List of Signup up to 50
    command save signup
    command delete signup

query lookup email is Text
  returns Signup or none
  reads Signups
  does
    Signups.by_email email

query waiting status is pending | confirmed
  returns List of Signup up to 20
  reads Signups
  does
    Signups.in_state status

query all_of_them
  returns List of Signup up to 50
  reads Signups
  does
    Signups.everyone

command register signup
  writes Signups
  does
    Signups.save signup

command forget signup
  writes Signups
  does
    Signups.delete signup
";

fn program() -> check::ir::Program {
    let c = check::check_sources(vec![Source::new("signup.mz", SIGNUP)]);
    let errs: Vec<String> = c.diags.iter().map(|d| d.to_string()).collect();
    assert!(!c.has_errors(), "{}", errs.join("\n\n"));
    c.program
}

#[test]
fn tables_come_from_the_ports() {
    let p = program();
    let tables = sql::tables(&p);
    assert_eq!(tables.len(), 1);
    let t = &tables[0];
    assert_eq!(t.name, "Signups");
    assert_eq!(t.columns[t.key].0, "id");
    let kinds: Vec<&str> = t.columns.iter().map(|(_, k)| k.word()).collect();
    assert_eq!(kinds, ["text", "text", "case", "json"]);
    // A second `find` is unique; a list query is indexed.
    assert_eq!(t.unique, [1]);
    assert_eq!(t.indexed, [2]);
    let s = sql::statements(t);
    assert_eq!(
        s.create,
        r#"CREATE TABLE IF NOT EXISTS "Signups" ("id" TEXT PRIMARY KEY, "email" TEXT, "status" TEXT, "tags" TEXT, "_version" INTEGER NOT NULL)"#
    );
    assert_eq!(
        s.indexes,
        [
            r#"CREATE UNIQUE INDEX IF NOT EXISTS "Signups_by_email" ON "Signups" ("email")"#,
            r#"CREATE INDEX IF NOT EXISTS "Signups_by_status" ON "Signups" ("status")"#,
        ]
    );
    assert_eq!(
        s.save,
        r#"INSERT INTO "Signups" ("id", "email", "status", "tags", "_version") VALUES (?, ?, ?, ?, ?) ON CONFLICT ("id") DO UPDATE SET "email" = excluded."email", "status" = excluded."status", "tags" = excluded."tags", "_version" = "Signups"."_version" + excluded."_version""#
    );
}

#[test]
fn every_generated_statement_passes_the_injection_check() {
    let p = program();
    let stmts = sql::all_statements(&p);
    assert!(stmts.len() > 10, "{stmts:?}");
    for s in &stmts {
        verify(s).unwrap_or_else(|e| panic!("{e}: {s}"));
    }
}

#[test]
fn the_injection_check_refuses_anything_but_fixed_text() {
    for (bad, why) in [
        (r#"SELECT "id" FROM "T" WHERE "id" = 'rob'"#, "a literal"),
        (r#"SELECT "id" FROM "T" WHERE "id" = 1"#, "a literal"),
        (r#"SELECT "id" FROM "T"; DROP TABLE "T""#, "second statement"),
        (r#"SELECT "id" FROM "T" -- hi"#, "comment"),
        (r#"SELECT "id" FROM "T" WHERE "a b" = ?"#, "not letters, digits and underscores"),
        (r#"SELECT "id" FROM "sqlite_master""#, "not letters, digits and underscores"),
        (r#"SELECT "id" FROM "T" UNION SELECT ?"#, "`UNION` is not one of the words"),
        (r#"SELECT "id FROM T"#, "unclosed name"),
    ] {
        let e = verify(bad).expect_err(bad);
        assert!(e.contains(why), "{bad}: {e}");
    }
}

/// Runs a script in the system sqlite3, if there is one, binding `?` values with `.param`.
fn sqlite(script: &str) -> Option<(String, String)> {
    let mut child = std::process::Command::new("sqlite3")
        .arg(":memory:")
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .ok()?;
    use std::io::Write;
    child.stdin.take().unwrap().write_all(script.as_bytes()).unwrap();
    let out = child.wait_with_output().unwrap();
    Some((
        String::from_utf8_lossy(&out.stdout).into(),
        String::from_utf8_lossy(&out.stderr).into(),
    ))
}

fn bound(stmt: &str, values: &[&str]) -> String {
    let mut s = String::from(".param clear\n");
    for (i, v) in values.iter().enumerate() {
        s.push_str(&format!(".param set ?{} {v}\n", i + 1));
    }
    s.push_str(stmt);
    s.push_str(";\n");
    s
}

#[test]
fn statements_run_in_sqlite() {
    let p = program();
    let t = &sql::tables(&p)[0];
    let s = sql::statements(t);
    let mut script = String::new();
    script.push_str(&format!("{};\n{};\n", sql::GUARD_TABLE, s.create));
    for i in &s.indexes {
        script.push_str(&format!("{i};\n"));
    }
    // A new row starts at version 1; saving it again bumps the version.
    script.push_str(&bound(&s.save, &["'a1'", "'rob@example.com'", "'pending'", "'[]'", "1"]));
    script.push_str(&bound(&s.save, &["'a1'", "'rob@example.com'", "'confirmed'", "'[]'", "1"]));
    script.push_str(&bound(&s.find[0], &["'a1'"]));
    // The guard passes while the version matches, and fails the statement when it doesn't.
    script.push_str(&bound(&s.guard_version, &["'a1'", "2"]));
    script.push_str("SELECT 'guard passed';\n");
    script.push_str(&bound(&s.guard_version, &["'a1'", "1"]));
    script.push_str(&bound(&s.guard_absent[1], &["'rob@example.com'"]));
    // A second row with the same email breaks the unique index.
    script.push_str(&bound(&s.save, &["'a2'", "'rob@example.com'", "'pending'", "'[]'", "1"]));
    script.push_str(&bound(&s.save, &["'a3'", "'kim@example.com'", "'pending'", "'[]'", "1"]));
    script.push_str(&bound(&s.filter[2], &["'pending'", "10"]));
    script.push_str(&bound(&s.delete, &["'a1'"]));
    script.push_str(&bound(&s.all, &["10"]));
    // A column added for a new field.
    script.push_str(&format!("{};\n", s.columns));
    let Some((out, err)) = sqlite(&script) else {
        eprintln!("no sqlite3 on PATH; skipped");
        return;
    };
    assert_eq!(
        out,
        "a1|rob@example.com|confirmed|[]|2\nguard passed\na3|kim@example.com|pending|[]|1\na3|kim@example.com|pending|[]|1\n\
0|id|TEXT|0||1\n1|email|TEXT|0||0\n2|status|TEXT|0||0\n3|tags|TEXT|0||0\n4|_version|INTEGER|1||0\n",
        "stderr: {err}"
    );
    let errors: Vec<&str> = err.lines().filter(|l| l.contains("constraint failed")).collect();
    assert_eq!(errors.len(), 3, "{err}");
    assert!(errors[0].contains("NOT NULL constraint failed: _maui_guard.ok"), "{err}");
    assert!(errors[1].contains("NOT NULL constraint failed: _maui_guard.ok"), "{err}");
    assert!(errors[2].contains("UNIQUE constraint failed: Signups.email"), "{err}");
}

#[test]
fn a_field_whose_stored_kind_changes_is_refused_at_deploy() {
    let p = program();
    assert_eq!(
        sql::snapshot(&p),
        "Signups key id\nSignups id text\nSignups email text\nSignups status case\nSignups tags json\n"
    );
    // Unchanged, a new field, or a dropped field: all fine.
    assert!(sql::changed_columns(&sql::snapshot(&p), &p).is_empty());
    assert!(sql::changed_columns("Signups id text\nSignups gone int\n", &p).is_empty());
    assert_eq!(
        sql::changed_columns("Signups key email\n", &p),
        [(
            "Signups is keyed by email and would now be keyed by id; a stored table keeps its key".to_string(),
            "keep `query find email`, and give the id lookup another name".to_string()
        )]
    );
    let changed = sql::changed_columns("Signups email int\n", &p);
    assert_eq!(
        changed,
        [(
            "Signups.email is stored as int and would now be text; rows already saved can't be read as text".to_string(),
            "keep email as it was, or add a field with a new name for the text value".to_string()
        )]
    );
}
