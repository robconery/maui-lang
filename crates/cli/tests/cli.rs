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
    assert!(out.contains("maui dev       open it in your browser"), "{out}");
    // A new project is a web app: rules, a presenter and a page, all checked.
    for f in ["counter.mz", "screen.mz", "pages/index.html", "pages/app.css"] {
        assert!(dir.join("counter").join(f).exists(), "{f}");
    }
    let (ok, out) = maui(&dir.join("counter"), &["check"]);
    assert!(out.contains("pages/index.html        ✓ checked against the operations"), "{out}");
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
    let (ok, out) = maui(&dir, &["new", "screen"]);
    assert!(!ok);
    assert!(
        out.contains("`screen` is taken by the template") && out.contains("fix: pick another name"),
        "{out}"
    );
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
            .ends_with("0 warnings, 15 budget warnings. Maui is happy, with a few notes above."),
        "{out}"
    );
    assert!(out.contains("no examples, 100 generated inputs"), "{out}");
    assert!(out.contains("1 of 1 example, 100 generated inputs"), "{out}");
}

#[test]
fn the_runs_demo_checks() {
    let (ok, out) = maui(&root(), &["check", "demo/runs"]);
    assert!(ok, "{out}");
    assert!(out.contains("✓ SQL"), "{out}");
    assert!(out.contains("0 warnings"), "{out}");
}

#[test]
fn the_teller_demo_checks_its_page() {
    let (ok, out) = maui(&root(), &["check", "demo/teller"]);
    assert!(ok, "{out}");
    assert!(out.contains("pages/index.html"), "{out}");
    assert!(out.contains("✓ checked against the operations"), "{out}");
    // With a Chrome on the machine the page is opened for real; without one the check says so.
    assert!(
        out.contains("✓ opened in Chrome: the presenter showed its first screen")
            || out.contains("- not opened in a browser: no Chrome, Chromium or Edge found"),
        "{out}"
    );
}

/// `maui check` opens the page in Chrome. A stand-in `google-chrome` on the PATH prints the page
/// the way `--dump-dom` would, so each answer selftest.js can leave is checked.
#[cfg(unix)]
fn check_with_browser(name: &str, dom: &str) -> (bool, String, String) {
    check_with_chrome_script(name, &format!("cat <<'PAGE'\n{dom}\nPAGE\n"))
}

#[cfg(unix)]
fn check_with_chrome_script(name: &str, script: &str) -> (bool, String, String) {
    use std::os::unix::fs::PermissionsExt;
    let d = scratch(name);
    let bin = d.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let app = d.join("app");
    std::fs::create_dir_all(app.join("pages")).unwrap();
    for f in ["account.mz", "money.mz", "teller.mz", "pages/index.html", "pages/teller.css"] {
        std::fs::copy(root().join("demo/teller").join(f), app.join(f)).unwrap();
    }
    let log = d.join("chrome.log");
    let chrome = format!("#!/bin/sh\necho \"$*\" > \"{}\"\n{script}", log.display());
    let f = bin.join("google-chrome");
    std::fs::write(&f, chrome).unwrap();
    std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let out = Command::new(env!("CARGO_BIN_EXE_maui"))
        .args(["check", "."])
        .current_dir(&app)
        .env("PATH", &path)
        .output()
        .unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    (out.status.success(), text, std::fs::read_to_string(&log).unwrap_or_default())
}

#[cfg(unix)]
#[test]
fn the_page_opens_in_headless_chrome() {
    let (ok, out, args) = check_with_browser(
        "chrome-pass",
        r#"<html><body><pre hidden="" data-maui-selftest="pass" data-maui-answered="1">the presenter showed its first screen</pre></body></html>"#,
    );
    assert!(ok, "{out}");
    assert!(
        out.contains("pages/index.html        ✓ opened in Chrome: the presenter showed its first screen"),
        "{out}"
    );
    assert!(args.contains("--headless") && args.contains("--dump-dom"), "{args}");
    assert!(args.contains("http://127.0.0.1:"), "{args}");
}

#[cfg(unix)]
#[test]
fn a_form_that_fails_in_chrome_is_pointed_at() {
    let (ok, out, _) = check_with_browser(
        "chrome-form",
        r#"<pre data-maui-selftest="fail">account/everyone failed when the page opened: no &lt;DB&gt; binding</pre>"#,
    );
    assert!(!ok, "{out}");
    assert!(out.contains("✗ failed in Chrome"), "{out}");
    assert!(
        out.contains("error: the page failed in Chrome: account/everyone failed when the page opened: no <DB> binding"),
        "{out}"
    );
    assert!(out.contains("pages/index.html:21:1"), "{out}");
    assert!(
        out.contains("= fix: run `maui dev`, open the page and read the browser console"),
        "{out}"
    );
    assert!(out.contains("1 error"), "{out}");
}

#[cfg(unix)]
#[test]
fn a_page_that_never_settles_fails() {
    let (ok, out, _) = check_with_browser(
        "chrome-wait",
        r#"<pre data-maui-selftest="waiting">the presenter's start query never finished</pre>"#,
    );
    assert!(!ok, "{out}");
    assert!(
        out.contains("error: the page failed in Chrome: the presenter's start query never finished in 10 seconds"),
        "{out}"
    );
    assert!(out.contains("pages/index.html:1:1"), "{out}");
    assert!(out.contains("= fix: run `maui dev`"), "{out}");
}

#[cfg(unix)]
#[test]
fn a_page_without_maui_js_fails() {
    let (ok, out, _) = check_with_browser("chrome-none", "<html><body>hello</body></html>");
    assert!(!ok, "{out}");
    assert!(
        out.contains("error: the page failed in Chrome: the page never ran maui.js"),
        "{out}"
    );
    assert!(out.contains("= fix: run `maui dev`"), "{out}");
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

/// `maui deploy` talks to Cloudflare through curl. Stand-ins for `curl` and `security` on the
/// PATH answer the way Cloudflare and the keychain would, and log what deploy sent.
#[cfg(unix)]
#[test]
fn deploy_uses_the_cloudflare_api_with_no_node() {
    use std::os::unix::fs::PermissionsExt;
    let d = scratch("deploy");
    let bin = d.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let app = d.join("app");
    std::fs::create_dir_all(&app).unwrap();
    for f in ["account.mz", "money.mz", "teller.mz"] {
        std::fs::copy(root().join("demo/teller").join(f), app.join(f)).unwrap();
    }
    let log = d.join("curl.log");
    let curl = format!(
        r#"#!/bin/sh
echo "ARGS $*" >> "{log}"
echo "STDIN $(cat)" >> "{log}"
case "$*" in
  *"/d1/database"*) echo '{{"result":{{"uuid":"db-123","name":"x"}},"success":true}}' ;;
  *"/workers/subdomain"*) echo '{{"result":{{"subdomain":"rob"}},"success":true}}' ;;
  *"v4/accounts "*|*"v4/accounts") echo '{{"result":[{{"id":"acct-9","name":"Rob"}}],"success":true}}' ;;
  *) echo '{{"result":{{}},"success":true,"errors":[]}}' ;;
esac
"#,
        log = log.display()
    );
    let security = "#!/bin/sh\necho test-token-xyz\n";
    for (name, body) in [("curl", curl.as_str()), ("security", security)] {
        let f = bin.join(name);
        std::fs::write(&f, body).unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let out = Command::new(env!("CARGO_BIN_EXE_maui"))
        .args(["deploy", "."])
        .current_dir(&app)
        .env("PATH", &path)
        .output()
        .unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "{text}");
    assert!(text.contains("made the D1 database app"), "{text}");
    assert!(text.contains("live at https://app.rob.workers.dev"), "{text}");
    assert!(text.contains("turn on Cloudflare Access"), "{text}");
    let sent = std::fs::read_to_string(&log).unwrap();
    // The token only ever goes over standard input.
    for line in sent.lines().filter(|l| l.starts_with("ARGS")) {
        assert!(!line.contains("test-token-xyz"), "{line}");
    }
    assert!(sent.contains(r#"STDIN header = "Authorization: Bearer test-token-xyz""#), "{sent}");
    assert!(
        sent.contains("-X PUT https://api.cloudflare.com/client/v4/accounts/acct-9/workers/scripts/app"),
        "{sent}"
    );
    assert!(sent.contains("app.wasm=@"), "{sent}");
    assert!(sent.contains("type=application/javascript+module"), "{sent}");
    assert!(!sent.contains("wrangler"), "{sent}");
    let meta = std::fs::read_to_string(app.join(".maui/worker/metadata.json")).unwrap();
    assert!(meta.contains(r#""bindings":[{"type":"d1","name":"DB","id":"db-123"}]"#), "{meta}");
    assert_eq!(std::fs::read_to_string(app.join(".maui/d1-id")).unwrap(), "db-123");
}

#[cfg(unix)]
#[test]
fn deploy_reports_what_cloudflare_refused() {
    use std::os::unix::fs::PermissionsExt;
    let d = scratch("deploy-refused");
    let bin = d.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let app = d.join("app");
    std::fs::create_dir_all(&app).unwrap();
    std::fs::copy(root().join("examples/money.mz"), app.join("money.mz")).unwrap();
    let curl =
        "#!/bin/sh\ncat > /dev/null\necho '{\"success\":false,\"errors\":[{\"code\":10000,\"message\":\"Authentication error\"}]}'\n";
    for (name, body) in [("curl", curl), ("security", "#!/bin/sh\necho t\n")] {
        let f = bin.join(name);
        std::fs::write(&f, body).unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let out = Command::new(env!("CARGO_BIN_EXE_maui"))
        .args(["deploy", "."])
        .current_dir(&app)
        .env("PATH", &path)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stderr).to_string();
    assert!(!out.status.success());
    assert!(
        text.contains("error: Cloudflare said no to GET accounts: Authentication error"),
        "{text}"
    );
    assert!(
        text.trim_end()
            .ends_with("fix: check that the token has Workers Scripts and D1 edit rights on this account"),
        "{text}"
    );
}

/// A page bigger than a pipe's buffer must still be read while Chrome writes it.
#[cfg(unix)]
#[test]
fn a_big_page_is_read_while_chrome_writes_it() {
    let (ok, out, _) = check_with_chrome_script(
        "chrome-big",
        "i=0; while [ $i -lt 4000 ]; do echo '<p>a line of a long page, repeated to fill the pipe</p>'; i=$((i+1)); done\necho '<pre data-maui-selftest=\"pass\">the presenter showed its first screen</pre>'\n",
    );
    assert!(ok, "{out}");
    assert!(out.contains("✓ opened in Chrome: the presenter showed its first screen"), "{out}");
}

/// A Chrome that refuses to run here is a note, like having none, not a failed page.
#[cfg(unix)]
#[test]
fn a_chrome_that_will_not_run_is_a_note() {
    let (ok, out, _) = check_with_chrome_script(
        "chrome-refuses",
        "echo 'Running as root without --no-sandbox is not supported.' >&2\nexit 1\n",
    );
    assert!(ok, "{out}");
    assert!(
        out.contains("- not opened in a browser: Chrome would not run: Running as root without --no-sandbox is not supported."),
        "{out}"
    );
}

/// Runs `maui deploy` on the teller demo with a stand-in curl, and returns what it printed.
#[cfg(unix)]
fn deploy_with_curl(name: &str, curl: &str) -> (bool, String) {
    use std::os::unix::fs::PermissionsExt;
    let d = scratch(name);
    let bin = d.join("bin");
    std::fs::create_dir_all(&bin).unwrap();
    let app = d.join("app");
    std::fs::create_dir_all(&app).unwrap();
    for f in ["account.mz", "money.mz", "teller.mz"] {
        std::fs::copy(root().join("demo/teller").join(f), app.join(f)).unwrap();
    }
    for (name, body) in [("curl", curl), ("security", "#!/bin/sh\necho t\n")] {
        let f = bin.join(name);
        std::fs::write(&f, body).unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o755)).unwrap();
    }
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());
    let out = Command::new(env!("CARGO_BIN_EXE_maui"))
        .args(["deploy", "."])
        .current_dir(&app)
        .env("PATH", &path)
        .output()
        .unwrap();
    let text = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    (out.status.success(), text)
}

#[cfg(unix)]
#[test]
fn deploy_refuses_a_token_that_sees_two_accounts() {
    let (ok, out) = deploy_with_curl(
        "deploy-two",
        "#!/bin/sh\ncat > /dev/null\necho '{\"result\":[{\"id\":\"a\",\"name\":\"Rob\",\"settings\":{\"x\":[{\"id\":\"n\"}]}},{\"id\":\"b\",\"name\":\"Work\"}],\"success\":true}'\n",
    );
    assert!(!ok, "{out}");
    assert!(
        out.contains("error: the token can see 2 Cloudflare accounts, and deploy won't guess which one"),
        "{out}"
    );
    assert!(out.contains("fix: make a token scoped to the one account to deploy to"), "{out}");
}

#[cfg(unix)]
#[test]
fn deploy_needs_a_token_that_sees_an_account() {
    let (ok, out) = deploy_with_curl(
        "deploy-none",
        "#!/bin/sh\ncat > /dev/null\necho '{\"result\":[],\"success\":true}'\n",
    );
    assert!(!ok, "{out}");
    assert!(out.contains("error: the token can't see any Cloudflare account"), "{out}");
    assert!(
        out.contains("fix: make a token with Account: Workers Scripts and D1 edit rights"),
        "{out}"
    );
}

#[cfg(unix)]
#[test]
fn deploy_says_when_it_cannot_reach_cloudflare() {
    let (ok, out) = deploy_with_curl(
        "deploy-offline",
        "#!/bin/sh\ncat > /dev/null\necho 'curl: (6) Could not resolve host: api.cloudflare.com' >&2\nexit 6\n",
    );
    assert!(!ok, "{out}");
    assert!(
        out.contains("error: could not reach Cloudflare: curl: (6) Could not resolve host: api.cloudflare.com"),
        "{out}"
    );
    assert!(
        out.contains("fix: check the network connection and run `maui deploy` again"),
        "{out}"
    );
}

#[cfg(unix)]
#[test]
fn deploy_says_when_the_database_has_no_id() {
    let (ok, out) = deploy_with_curl(
        "deploy-noid",
        "#!/bin/sh\ncat > /dev/null\ncase \"$*\" in\n  *d1/database*) echo '{\"result\":{\"name\":\"app\"},\"success\":true}' ;;\n  *) echo '{\"result\":[{\"id\":\"acct-9\"}],\"success\":true}' ;;\nesac\n",
    );
    assert!(!ok, "{out}");
    assert!(out.contains("error: Cloudflare made the database but sent no id"), "{out}");
    assert!(
        out.contains("fix: find the database `app` in the dashboard and put its id in"),
        "{out}"
    );
}
