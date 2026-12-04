//! Runs the `maui` binary the way a person or an agent would.

use std::path::{Path, PathBuf};
use std::process::Command;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").canonicalize().unwrap()
}

fn maui(dir: &Path, args: &[&str]) -> (bool, String) {
    let out = Command::new(env!("CARGO_BIN_EXE_maui"))
        .args(args)
        .current_dir(dir)
        .output()
        .unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    (out.status.success(), text)
}

fn scratch(name: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("maui-cli-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

/// Each architecture rule has a folder that passes and one that fails with this exact message and fix.
const ARCH: &[(&str, &str, &str)] = &[
    (
        "undeclared_dependency",
        "error: Aa calls Bb.make, but Bb is not in uses",
        "= fix: add `uses Bb` to the module header",
    ),
    ("dependency_cycle", "error: dependency cycle: Aa uses Bb uses Aa", "= fix:"),
    ("fan_out_cap", "error: Aa uses 6 modules; the fan-out cap is 5", "= fix:"),
    (
        "query_writes",
        "error: query grow writes Store; a query never writes",
        "= fix: make it a command, or change `writes` to `reads`",
    ),
    ("io_outside_port", "error: Mailer is not a declared port or a module", "= fix:"),
    ("owned_type", "warning: query twice neither takes nor returns Aa", "= fix:"),
    (
        "cohesion",
        "warning: module Aa splits into groups that share no types: size_of | twice",
        "= fix:",
    ),
];

#[test]
fn architecture_fixtures() {
    let root = root();
    for (rule, message, fix) in ARCH {
        let pass = format!("tests/arch/{rule}/pass");
        let (ok, out) = maui(&root, &["check", &pass]);
        assert!(ok, "{pass} should pass:\n{out}");
        assert!(
            !out.contains("error:") && !out.contains("warning:"),
            "{pass} should be clean:\n{out}"
        );

        let fail = format!("tests/arch/{rule}/fail");
        let (ok, out) = maui(&root, &["check", &fail]);
        let is_error = message.starts_with("error:");
        assert_eq!(ok, !is_error, "{fail}: exit status\n{out}");
        let at = out.find(message).unwrap_or_else(|| panic!("{fail} should say `{message}`:\n{out}"));
        let rest = &out[at..];
        let block = &rest[..rest.find("\n\n").unwrap_or(rest.len())];
        assert!(block.contains(" --> "), "{fail}: message should point at a source line:\n{block}");
        let last = block.lines().last().unwrap().trim();
        assert!(last.starts_with(fix), "{fail}: last line should be the fix `{fix}`, got `{last}`");
    }
}

#[test]
fn a_module_using_a_failed_one_is_not_shown_as_checked() {
    let (_, out) = maui(&root(), &["check", "tests/arch/dependency_cycle/fail"]);
    assert!(out.contains("Bb                      ✗ uses Aa, which failed"), "{out}");
    assert!(!out.contains("✓ checked"), "{out}");
}

#[test]
fn examples_check_clean() {
    let (ok, out) = maui(&root(), &["check", "examples"]);
    assert!(ok, "{out}");
    assert!(out.contains("Free plan budget"), "{out}");
}

#[test]
fn new_project_passes_check() {
    let dir = scratch("new");
    let (ok, out) = maui(&dir, &["new", "counter"]);
    assert!(ok, "{out}");
    let (ok, out) = maui(&dir.join("counter"), &["check"]);
    assert!(ok, "a new project must pass check:\n{out}");
    assert!(!out.contains("warning:"), "{out}");
    assert!(
        out.trim_end().ends_with("0 warnings. Maui does a happy wiggle."),
        "a new project gets a happy wiggle:\n{out}"
    );
    let (ok, out) = maui(&dir, &["new", "counter"]);
    assert!(!ok);
    assert!(out.contains("counter already exists") && out.contains("fix: "), "{out}");
    let (ok, out) = maui(&dir, &["new", "9lives"]);
    assert!(!ok);
    assert!(out.contains("fix: start the name with a letter"), "{out}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn teach_writes_and_replaces_the_reference() {
    let dir = scratch("teach");
    std::fs::write(dir.join("CLAUDE.md"), "# My project\n").unwrap();
    assert!(maui(&dir, &["teach"]).0);
    assert!(maui(&dir, &["teach"]).0);
    let text = std::fs::read_to_string(dir.join("CLAUDE.md")).unwrap();
    assert!(text.starts_with("# My project\n"), "{text}");
    assert_eq!(
        text.matches("maui reference: start").count(),
        1,
        "teach twice must not duplicate:\n{text}"
    );
    assert!(text.contains("query") && text.contains("requires"), "{text}");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn read_shows_margin_marks() {
    let (ok, out) = maui(&root(), &["read", "examples/account.mz"]);
    assert!(ok, "{out}");
    assert!(out.contains("~   ensures") || out.contains("~   requires"), "{out}");
    assert!(out.contains("✓   example"), "{out}");
}

#[test]
fn a_mistyped_command_gets_a_suggestion() {
    let (ok, out) = maui(&root(), &["chekc"]);
    assert!(!ok);
    assert!(out.contains("error: unknown command `chekc`"), "{out}");
    assert!(out.trim_end().ends_with("fix: did you mean `maui check`?"), "{out}");
    let (ok, out) = maui(&root(), &["fetch"]);
    assert!(!ok);
    assert!(
        out.trim_end()
            .ends_with("fix: run one of: new, check, read, dev, deploy, teach, ship"),
        "{out}"
    );
    let (ok, out) = maui(&root(), &["ship", "hello"]);
    assert!(!ok);
    assert!(
        out.trim_end()
            .ends_with("fix: commit with git for now; ship arrives in build step 9"),
        "{out}"
    );
}

#[test]
fn a_clean_check_ends_with_approval() {
    let (ok, out) = maui(&root(), &["check", "examples"]);
    assert!(ok, "{out}");
    // The examples leave some operations without `expects`, so the dog has notes.
    assert!(
        out.trim_end()
            .ends_with("0 warnings, 11 budget warnings. Maui is happy, with a few notes above."),
        "{out}"
    );
    assert!(out.contains("no examples, 100 generated inputs"), "{out}");
    assert!(out.contains("1 of 1 example, 100 generated inputs"), "{out}");
}

#[test]
fn the_teller_demo_checks_its_page() {
    let (ok, out) = maui(&root(), &["check", "demo/teller"]);
    assert!(ok, "{out}");
    assert!(out.contains("pages/index.html"), "{out}");
    assert!(out.contains("✓ checked against the operations"), "{out}");
}

#[test]
fn a_broken_page_fails_the_check() {
    let d = scratch("broken-page");
    for f in ["account.mz", "money.mz", "teller.mz"] {
        std::fs::copy(root().join("demo/teller").join(f), d.join(f)).unwrap();
    }
    std::fs::create_dir_all(d.join("pages")).unwrap();
    std::fs::write(d.join("pages/index.html"), "<form data-maui=\"account/lokup\"></form>\n").unwrap();
    let (ok, out) = maui(&d, &["check", "."]);
    assert!(!ok, "{out}");
    assert!(
        out.contains("error: data-maui names `account/lokup`, which isn't an operation"),
        "{out}"
    );
    assert!(out.contains("pages/index.html:1:7"), "{out}");
    assert!(out.contains("= fix: did you mean `data-maui=\"account/lookup\"`?"), "{out}");
}
