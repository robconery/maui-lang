//! The SQL behind storage ports. Only the compiler writes SQL: every statement is built here,
//! from names the parser has already checked, and every value reaches D1 as a bound `?`.
//! `verify` proves that of each statement, and `maui check` reports it.

use crate::ir::*;

/// How a column's value is stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColKind {
    /// Int, Time and types wrapped `as Int`: an INTEGER.
    Int,
    /// true and false as 1 and 0.
    Bool,
    /// Text, Id and types wrapped `as Text`.
    Text,
    /// A case, stored by name.
    Case,
    /// A record or a list, stored as JSON text.
    Json,
}

impl ColKind {
    fn sql_type(self) -> &'static str {
        match self {
            ColKind::Int | ColKind::Bool => "INTEGER",
            ColKind::Text | ColKind::Case | ColKind::Json => "TEXT",
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            ColKind::Int => "int",
            ColKind::Bool => "bool",
            ColKind::Text => "text",
            ColKind::Case => "case",
            ColKind::Json => "json",
        }
    }
}

/// One storage port's table.
#[derive(Debug, Clone)]
pub struct Table {
    pub name: String,
    pub row: TypeId,
    /// The column that keys rows.
    pub key: usize,
    /// One column per field of the row, in field order.
    pub columns: Vec<(String, ColKind)>,
    /// Columns a `find` other than the key looks up: each gets a unique index.
    pub unique: Vec<usize>,
    /// Columns a list query looks up: each gets an index.
    pub indexed: Vec<usize>,
}

/// Every statement one table needs. Values are bound in the order the comments give.
#[derive(Debug, Clone)]
pub struct TableSql {
    pub create: String,
    /// Lists the table's columns, so columns for new fields can be added.
    pub columns: String,
    /// `ALTER TABLE ... ADD COLUMN`, one per column, used for fields the table doesn't have yet.
    pub add_column: Vec<String>,
    pub indexes: Vec<String>,
    /// The row whose column equals ?, one per column. Only lookup columns are used.
    pub find: Vec<String>,
    /// Rows whose column equals ?, in key order, at most ?.
    pub filter: Vec<String>,
    /// The first ? rows in key order.
    pub all: String,
    /// Writes a row: every column in order, then 1.
    pub save: String,
    /// Removes the row whose key is ?.
    pub delete: String,
    /// Fails the batch unless the row keyed ? still has version ?.
    pub guard_version: String,
    /// Fails the batch if a row's column equals ?, one per column. Only lookup columns are used.
    pub guard_absent: Vec<String>,
}

/// The table every guard writes into. Its one column is NOT NULL, so a guard that fires
/// fails the whole batch and nothing in it is written.
pub const GUARD_TABLE: &str = "CREATE TABLE IF NOT EXISTS \"_maui_guard\" (\"ok\" INTEGER NOT NULL)";

/// One version per table, counted up by every batch that writes to it. A command that read a
/// list guards on its table's version, since any write to the table could change the list.
pub const TABLES_TABLE: &str = "CREATE TABLE IF NOT EXISTS \"_maui_tables\" (\"name\" TEXT PRIMARY KEY, \"version\" INTEGER NOT NULL)";
/// The version of the table named ?.
pub const TABLE_VERSION: &str = "SELECT \"version\" FROM \"_maui_tables\" WHERE \"name\" = ?";
/// Counts up the version of the table named ?, by ? (always 1).
pub const TABLE_BUMP: &str = "INSERT INTO \"_maui_tables\" (\"name\", \"version\") VALUES (?, ?) ON CONFLICT (\"name\") DO UPDATE SET \"version\" = \"_maui_tables\".\"version\" + excluded.\"version\"";
/// Fails the batch unless the table named ? still has version ? (NULL if never written).
pub const GUARD_TABLE_VERSION: &str =
    "INSERT INTO \"_maui_guard\" (\"ok\") SELECT NULL WHERE (SELECT \"version\" FROM \"_maui_tables\" WHERE \"name\" = ?) IS NOT ?";

pub fn col_kind(p: &Program, t: &Ty) -> ColKind {
    match t {
        Ty::Int | Ty::Time => ColKind::Int,
        Ty::Bool => ColKind::Bool,
        Ty::Text | Ty::Id => ColKind::Text,
        Ty::Choice(_) => ColKind::Case,
        Ty::Wrap(id) => match &p.types[*id].kind {
            TypeKind::Wrap(b) => col_kind(p, b),
            TypeKind::Record(_) => ColKind::Json,
        },
        Ty::Opt(inner) => col_kind(p, inner),
        _ => ColKind::Json,
    }
}

/// One table per storage port, in the order ports are declared.
pub fn tables(p: &Program) -> Vec<Table> {
    let mut out = Vec::new();
    for m in &p.mods {
        for port in &m.ports {
            let Some((row, key)) = port.key else { continue };
            let columns: Vec<(String, ColKind)> = p.fields(row).iter().map(|(n, t)| (n.clone(), col_kind(p, t))).collect();
            let mut unique = Vec::new();
            let mut indexed = Vec::new();
            for &id in &port.ops {
                let po = &p.port_ops[id];
                let Some((_, f)) = po.key_field else { continue };
                match po.store {
                    Some(StoreOp::Find) if f != key && !unique.contains(&f) => unique.push(f),
                    Some(StoreOp::Where) if f != key && !indexed.contains(&f) => indexed.push(f),
                    _ => {}
                }
            }
            indexed.retain(|f| !unique.contains(f));
            out.push(Table {
                name: port.name.clone(),
                row,
                key,
                columns,
                unique,
                indexed,
            });
        }
    }
    out
}

fn q(name: &str) -> String {
    format!("\"{name}\"")
}

pub fn statements(t: &Table) -> TableSql {
    let tn = q(&t.name);
    let key = q(&t.columns[t.key].0);
    let defs: Vec<String> = t
        .columns
        .iter()
        .enumerate()
        .map(|(i, (n, k))| {
            if i == t.key {
                format!("{} {} PRIMARY KEY", q(n), k.sql_type())
            } else {
                format!("{} {}", q(n), k.sql_type())
            }
        })
        .collect();
    let cols: Vec<String> = t.columns.iter().map(|(n, _)| q(n)).collect();
    let select = format!("SELECT {}, \"_version\" FROM {tn}", cols.join(", "));
    let mut indexes = Vec::new();
    for &f in &t.unique {
        let c = &t.columns[f].0;
        indexes.push(format!(
            "CREATE UNIQUE INDEX IF NOT EXISTS {} ON {tn} ({})",
            q(&format!("{}_by_{c}", t.name)),
            q(c)
        ));
    }
    for &f in &t.indexed {
        let c = &t.columns[f].0;
        indexes.push(format!(
            "CREATE INDEX IF NOT EXISTS {} ON {tn} ({})",
            q(&format!("{}_by_{c}", t.name)),
            q(c)
        ));
    }
    let updates: Vec<String> = t
        .columns
        .iter()
        .enumerate()
        .filter(|(i, _)| *i != t.key)
        .map(|(_, (n, _))| format!("{} = excluded.{}", q(n), q(n)))
        .chain(std::iter::once(format!("\"_version\" = {tn}.\"_version\" + excluded.\"_version\"")))
        .collect();
    TableSql {
        create: format!(
            "CREATE TABLE IF NOT EXISTS {tn} ({}, \"_version\" INTEGER NOT NULL)",
            defs.join(", ")
        ),
        columns: format!("PRAGMA table_info({tn})"),
        add_column: t
            .columns
            .iter()
            .map(|(n, k)| format!("ALTER TABLE {tn} ADD COLUMN {} {}", q(n), k.sql_type()))
            .collect(),
        indexes,
        find: t.columns.iter().map(|(n, _)| format!("{select} WHERE {} = ?", q(n))).collect(),
        filter: t
            .columns
            .iter()
            .map(|(n, _)| format!("{select} WHERE {} = ? ORDER BY {key} LIMIT ?", q(n)))
            .collect(),
        all: format!("{select} ORDER BY {key} LIMIT ?"),
        save: format!(
            "INSERT INTO {tn} ({}, \"_version\") VALUES ({}) ON CONFLICT ({key}) DO UPDATE SET {}",
            cols.join(", "),
            vec!["?"; cols.len() + 1].join(", "),
            updates.join(", ")
        ),
        delete: format!("DELETE FROM {tn} WHERE {key} = ?"),
        guard_version: format!(
            "INSERT INTO \"_maui_guard\" (\"ok\") SELECT NULL WHERE NOT EXISTS (SELECT \"_version\" FROM {tn} WHERE {key} = ? AND \"_version\" = ?)"
        ),
        guard_absent: t
            .columns
            .iter()
            .map(|(n, _)| {
                format!(
                    "INSERT INTO \"_maui_guard\" (\"ok\") SELECT NULL WHERE EXISTS (SELECT \"_version\" FROM {tn} WHERE {} = ?)",
                    q(n)
                )
            })
            .collect(),
    }
}

/// Every statement a deployed app carries: the guard table, then each table's statements.
/// The Worker gets exactly these, so checking them checks all the SQL it can run.
pub fn all_statements(p: &Program) -> Vec<String> {
    let mut out: Vec<String> = [GUARD_TABLE, TABLES_TABLE, TABLE_VERSION, TABLE_BUMP, GUARD_TABLE_VERSION]
        .iter()
        .map(|s| s.to_string())
        .collect();
    for t in tables(p) {
        let s = statements(&t);
        out.push(s.create);
        out.push(s.columns);
        out.extend(s.add_column);
        out.extend(s.indexes);
        out.extend(s.find);
        out.extend(s.filter);
        out.push(s.all);
        out.push(s.save);
        out.push(s.delete);
        out.push(s.guard_version);
        out.extend(s.guard_absent);
    }
    out
}

/// The only words a statement may use outside quotes.
const WORDS: &[&str] = &[
    "ADD",
    "ALTER",
    "AND",
    "BY",
    "COLUMN",
    "CONFLICT",
    "CREATE",
    "DELETE",
    "DO",
    "EXISTS",
    "FROM",
    "IF",
    "INDEX",
    "INSERT",
    "INTEGER",
    "INTO",
    "IS",
    "KEY",
    "LIMIT",
    "NOT",
    "NULL",
    "ON",
    "ORDER",
    "PRAGMA",
    "PRIMARY",
    "SELECT",
    "SET",
    "TABLE",
    "TEXT",
    "UNIQUE",
    "UPDATE",
    "VALUES",
    "WHERE",
    "excluded",
    "table_info",
];

/// Checks that a statement is fixed text with every value bound: only the words above,
/// double-quoted names made of letters, digits and underscores, punctuation, and `?`.
/// No string or number literal, comment or second statement can appear, so nothing a
/// request sends can change what the statement does.
pub fn verify(stmt: &str) -> Result<(), String> {
    let mut chars = stmt.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match c {
            ' ' | '(' | ')' | ',' | '.' | '=' | '+' | '?' => {}
            '"' => {
                let start = i + 1;
                let mut end = None;
                for (j, d) in chars.by_ref() {
                    if d == '"' {
                        end = Some(j);
                        break;
                    }
                }
                let Some(end) = end else {
                    return Err(format!("an unclosed name at character {i}"));
                };
                let name = &stmt[start..end];
                let ok = name.chars().next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
                    && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                    && !name.to_ascii_lowercase().starts_with("sqlite_");
                if !ok {
                    return Err(format!("the name \"{name}\" is not letters, digits and underscores"));
                }
            }
            c if c.is_ascii_alphabetic() || c == '_' => {
                let mut end = i + c.len_utf8();
                while let Some(&(j, d)) = chars.peek() {
                    if d.is_ascii_alphanumeric() || d == '_' {
                        chars.next();
                        end = j + d.len_utf8();
                    } else {
                        break;
                    }
                }
                let word = &stmt[i..end];
                if !WORDS.contains(&word) {
                    return Err(format!("`{word}` is not one of the words generated SQL uses"));
                }
            }
            _ => return Err(format!("`{c}` at character {i}: a literal, comment or second statement")),
        }
    }
    Ok(())
}

/// Whether the program uses storage at all.
pub fn has_storage(p: &Program) -> bool {
    p.port_ops.iter().any(|po| po.store.is_some())
}

/// What the deployed tables hold, one `Table column kind` line per column, kept by
/// `maui deploy` in `.maui/columns` to compare the next deploy against.
pub fn snapshot(p: &Program) -> String {
    let mut s = String::new();
    for t in tables(p) {
        s.push_str(&format!("{} key {}\n", t.name, t.columns[t.key].0));
        for (c, k) in &t.columns {
            s.push_str(&format!("{} {c} {}\n", t.name, k.word()));
        }
    }
    s
}

/// Fields whose stored kind changed since the last deploy, as one error line and its fix.
/// A new field gets a column and an old one keeps its column, so only a changed kind is
/// refused: rows already stored would no longer read as the new type.
pub fn changed_columns(previous: &str, p: &Program) -> Vec<(String, String)> {
    let now = snapshot(p);
    let mut out = Vec::new();
    for line in previous.lines() {
        let mut parts = line.split_whitespace();
        let (Some(t), Some(c), Some(k)) = (parts.next(), parts.next(), parts.next()) else {
            continue;
        };
        if c == "key" {
            // The key is the table's PRIMARY KEY, which a stored table can't change.
            let key_line = format!("{t} key ");
            let now_key = now.lines().find_map(|l| l.strip_prefix(key_line.as_str()));
            if let Some(new) = now_key.filter(|n| *n != k) {
                out.push((
                    format!("{t} is keyed by {k} and would now be keyed by {new}; a stored table keeps its key"),
                    format!("keep `query find {k}`, and give the {new} lookup another name"),
                ));
            }
            continue;
        }
        let Some(new) = now.lines().find_map(|l| {
            let mut q = l.split_whitespace();
            (q.next() == Some(t) && q.next() == Some(c)).then(|| q.next().unwrap_or("").to_string())
        }) else {
            continue;
        };
        if new != k {
            out.push((
                format!("{t}.{c} is stored as {k} and would now be {new}; rows already saved can't be read as {new}"),
                format!("keep {c} as it was, or add a field with a new name for the {new} value"),
            ));
        }
    }
    out
}
