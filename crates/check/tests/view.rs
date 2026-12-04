//! `maui check` reads a project's pages against its operations. Each error has a test that
//! asserts its message and its fix, on the teller demo with one thing broken.

use syntax::Source;

const DEMO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../../demo/teller");

fn program() -> check::ir::Program {
    let mut srcs = Vec::new();
    for f in ["account.mz", "money.mz", "teller.mz"] {
        let path = format!("{DEMO}/{f}");
        srcs.push(Source::new(path.clone(), std::fs::read_to_string(&path).unwrap()));
    }
    let c = check::check_sources(srcs);
    assert!(!c.has_errors(), "{:?}", c.diags);
    c.program
}

fn page() -> String {
    std::fs::read_to_string(format!("{DEMO}/pages/index.html")).unwrap()
}

fn diags(html: &str) -> Vec<syntax::Diag> {
    check::view::check_page(&program(), &Source::new("pages/index.html", html))
}

/// Replaces `from` once in the demo page and expects this error first. Later errors may follow
/// from it, as when a list that isn't one leaves its items without a type.
fn first(from: &str, to: &str, msg: &str, fix: &str) {
    let html = page();
    assert!(html.contains(from), "the demo page lost `{from}`");
    let d = diags(&html.replacen(from, to, 1));
    assert!(!d.is_empty());
    assert_eq!(d[0].msg, msg);
    assert_eq!(d[0].fix, fix);
}

/// Replaces `from` once in the demo page and expects exactly one error with this message and fix.
fn broken(from: &str, to: &str, msg: &str, fix: &str) {
    let html = page();
    assert!(html.contains(from), "the demo page lost `{from}`");
    let d = diags(&html.replacen(from, to, 1));
    assert_eq!(d.len(), 1, "{d:#?}");
    assert_eq!(d[0].msg, msg);
    assert_eq!(d[0].fix, fix);
    assert!(
        d[0].source.contains(to.lines().next().unwrap()),
        "the error points at the broken line"
    );
}

#[test]
fn the_demo_page_passes() {
    assert!(diags(&page()).is_empty());
}

#[test]
fn an_unknown_operation() {
    broken(
        r#"data-maui="account/lookup""#,
        r#"data-maui="account/lokup""#,
        "data-maui names `account/lokup`, which isn't an operation",
        r#"did you mean `data-maui="account/lookup"`?"#,
    );
}

#[test]
fn a_missing_parameter_and_a_misnamed_input() {
    let html = page().replacen(r#"<label>Deposit <input name="amount""#, r#"<label>Deposit <input name="amt""#, 1);
    let d = diags(&html);
    assert_eq!(d.len(), 2, "{d:#?}");
    assert_eq!(d[0].msg, "account/deposit has no parameter `amt`");
    assert_eq!(d[0].fix, "name it one of: amount, account");
    assert_eq!(d[1].msg, "this form calls account/deposit but sends no `amount`");
    assert_eq!(d[1].fix, r#"add `<input name="amount">`"#);
}

#[test]
fn a_screen_field_that_does_not_exist() {
    broken(
        r#"data-maui-text="message""#,
        r#"data-maui-text="mesage""#,
        "data-maui-text reads `mesage`, and Teller has no field `mesage`",
        "did you mean `message`?",
    );
}

#[test]
fn a_nested_screen_field() {
    broken(
        r#"data-maui-text="account.balance""#,
        r#"data-maui-text="account.balanse""#,
        "data-maui-text reads `account.balanse`, and account has no field `balanse`",
        "did you mean `account.balance`?",
    );
}

#[test]
fn a_case_that_does_not_exist() {
    broken(
        r#"data-maui-show="account">"#,
        r#"data-maui-show="tone:great">"#,
        "`tone` is never `great`",
        "use one of: quiet, good, bad",
    );
}

#[test]
fn a_handler_that_takes_the_wrong_answer() {
    broken(
        r#"<form data-maui="account/withdraw" data-maui-then="teller/saved""#,
        r#"<form data-maui="account/withdraw" data-maui-then="teller/refused""#,
        "account/withdraw answers with Account, and teller/refused takes `reason` as Text",
        "make `reason` an Account in teller/refused",
    );
}

#[test]
fn an_else_handler_that_does_not_take_text() {
    broken(
        r#"data-maui-then="teller/found" data-maui-else="teller/refused""#,
        r#"data-maui-then="teller/found" data-maui-else="teller/saved""#,
        "teller/saved gets the `because` reason, which is Text",
        "take the reason as `reason is Text`",
    );
}

#[test]
fn a_handler_outside_the_presenter() {
    broken(
        r#"data-maui-then="teller/found""#,
        r#"data-maui-then="account/lookup""#,
        "data-maui-then names `account/lookup`, which isn't a query of the presenter Teller",
        r#"use one of: teller/start, teller/found, teller/saved, teller/refused, teller/listed, teller/picked"#,
    );
}

#[test]
fn an_event_that_needs_a_value() {
    broken(
        r#"data-maui-event="teller/start""#,
        r#"data-maui-event="teller/refused""#,
        "teller/refused takes a value besides the screen, and a button has none to give",
        "make it take only the screen, or put the button in a `<template data-maui-each>`",
    );
}

#[test]
fn an_unknown_presenter() {
    let html = page().replacen(r#"data-maui-presenter="teller""#, r#"data-maui-presenter="teler""#, 1);
    let d = diags(&html);
    assert_eq!(d[0].msg, "data-maui-presenter names `teler`, which isn't a module");
    assert_eq!(d[0].fix, r#"did you mean `data-maui-presenter="teller"`?"#);
}

#[test]
fn bindings_without_a_presenter() {
    let html = page().replacen(r#" data-maui-presenter="teller""#, "", 1);
    let d = diags(&html);
    assert!(!d.is_empty());
    assert_eq!(d[0].msg, "data-maui-text reads the screen, and this page has no presenter");
    assert_eq!(d[0].fix, r#"add `data-maui-presenter="module"` to the <body>"#);
}

#[test]
fn a_presenter_without_start() {
    let p = program();
    let html = r#"<body data-maui-presenter="account"></body>"#;
    let d = check::view::check_page(&p, &Source::new("pages/x.html", html));
    assert_eq!(d[0].msg, "the presenter Account has no `start` query");
    assert_eq!(d[0].fix, "add `query start` that returns the first screen");
}

#[test]
fn data_maui_on_something_other_than_a_form() {
    let p = program();
    let html = r#"<div data-maui="account/lookup"></div>"#;
    let d = check::view::check_page(&p, &Source::new("pages/x.html", html));
    assert_eq!(d[0].msg, "data-maui is on a <div>, and it only connects forms");
    assert_eq!(d[0].fix, "put it on a <form>, or call `Maui.call` from a script");
    assert_eq!((d[0].line, d[0].col), (1, 1));
}

#[test]
fn comments_and_scripts_are_not_read() {
    let p = program();
    let html = "<!-- <form data-maui=\"nope/nope\"> -->\n<script>const s = '<form data-maui=\"no/no\">';</script>\n";
    assert!(check::view::check_page(&p, &Source::new("pages/x.html", html)).is_empty());
}

/// Presenters that break the rules, next to the demo's modules.
const TAGS: &str = r#"module Tags
  owns Tags
    names  List of Text up to 3 or none

query start
  returns Tags
  does
    Tags with names: none
"#;

const PANELS: &str = r#"module Panel
  owns Panel
    id     Id
    level  low | high
  port Store
    query find id
      returns Panel or none
    command save panel

query start
  returns Panel
  does
    Panel with id: "p", level: low

query level_of panel
  returns Int
  does
    1

query both panel, first: a is Text, second: b is Text
  returns Panel
  does
    panel

query peek panel
  returns Panel
  reads Store
  does
    panel

command poke panel
  writes Store
  does
    Store.save panel
"#;

const WIDE: &str = r#"module Wide
  owns Wide
    size  Int

query start size is Int
  returns Wide
  does
    Wide with size: size
"#;

const FLAT: &str = r#"module Flat
  owns Flat as Int

query start
  returns Flat
  does
    1
"#;

fn with_panels(html: &str) -> Vec<syntax::Diag> {
    let mut srcs = Vec::new();
    for f in ["account.mz", "money.mz", "teller.mz"] {
        let path = format!("{DEMO}/{f}");
        srcs.push(Source::new(path.clone(), std::fs::read_to_string(&path).unwrap()));
    }
    srcs.push(Source::new("panel.mz", PANELS));
    srcs.push(Source::new("wide.mz", WIDE));
    srcs.push(Source::new("flat.mz", FLAT));
    srcs.push(Source::new("tags.mz", TAGS));
    let c = check::check_sources(srcs);
    assert!(!c.has_errors(), "{:#?}", c.diags);
    check::view::check_page(&c.program, &Source::new("pages/x.html", html))
}

fn one(d: Vec<syntax::Diag>, msg: &str, fix: &str) {
    assert_eq!(d.len(), 1, "{d:#?}");
    assert_eq!(d[0].msg, msg);
    assert_eq!(d[0].fix, fix);
}

#[test]
fn a_handler_that_is_a_command() {
    one(
        with_panels(r#"<body data-maui-presenter="panel"><button data-maui-event="panel/poke">x</button>"#),
        "`panel/poke` is a command, and a presenter only has queries",
        "make it a query that returns the screen",
    );
}

#[test]
fn a_handler_that_does_not_return_the_screen() {
    one(
        with_panels(r#"<body data-maui-presenter="panel"><button data-maui-event="panel/level_of">x</button>"#),
        "`panel/level_of` doesn't return the screen, Panel",
        "give it `returns Panel`",
    );
}

#[test]
fn a_handler_that_takes_two_values() {
    one(
        with_panels(r#"<body data-maui-presenter="panel"><button data-maui-event="panel/both">x</button>"#),
        "`panel/both` takes 2 values besides the screen, and a page can hand it one",
        "take the screen and at most one other value",
    );
}

#[test]
fn a_handler_that_reads_a_port() {
    one(
        with_panels(r#"<body data-maui-presenter="panel"><button data-maui-event="panel/peek">x</button>"#),
        "`panel/peek` reads Store, and a presenter runs in the browser with no ports",
        "move the read into an operation the form calls, and hand its answer to the presenter",
    );
}

#[test]
fn a_start_that_takes_parameters() {
    one(
        with_panels(r#"<body data-maui-presenter="wide">"#),
        "Wide.start takes parameters",
        "make `start` take nothing: it builds the first screen",
    );
}

#[test]
fn a_start_that_is_not_a_record() {
    one(
        with_panels(r#"<body data-maui-presenter="flat">"#),
        "Flat.start doesn't return a record",
        "return the screen's type, with its fields",
    );
}

#[test]
fn a_handler_on_a_page_with_no_presenter() {
    one(
        diags(r#"<form data-maui="account/lookup" data-maui-then="teller/found"><input name="id"></form>"#),
        "data-maui-then needs a presenter, and this page has none",
        r#"add `data-maui-presenter="module"` to the <body>"#,
    );
}

#[test]
fn show_with_no_presenter() {
    one(
        diags(r#"<p data-maui-show="account"></p>"#),
        "data-maui-show reads the screen, and this page has no presenter",
        r#"add `data-maui-presenter="module"` to the <body>"#,
    );
}

#[test]
fn a_case_on_a_field_that_is_not_a_choice() {
    broken(
        r#"data-maui-show="account">"#,
        r#"data-maui-show="message:hi">"#,
        "`message:hi` matches a case, and `message` is Text",
        r#"write `data-maui-show="message"` to show it while it is set"#,
    );
}

#[test]
fn a_path_into_a_value_with_no_fields() {
    broken(
        r#"data-maui-text="message""#,
        r#"data-maui-text="message.first""#,
        "data-maui-text reads `message.first`, but `message` has no fields",
        "end the path at a field that exists",
    );
}

#[test]
fn an_input_for_a_field_that_does_not_exist() {
    broken(
        r#"<input type="hidden" name="account.id" data-maui-value="account.id">
      <label>Deposit"#,
        r#"<input type="hidden" name="account.idd" data-maui-value="account.id">
      <label>Deposit"#,
        "Account has no field `idd`, so `account.idd` can't be sent",
        r#"did you mean `name="account.id"`?"#,
    );
}

#[test]
fn disabled_inputs_and_textarea_text_are_not_read() {
    let html = r#"<form data-maui="account/lookup"><input name="id"><input name="nope" disabled><textarea><form data-maui="x/y"></textarea></form>"#;
    assert!(diags(html).is_empty(), "{:#?}", diags(html));
}

#[test]
fn each_goes_on_a_template() {
    first(
        r#"<template data-maui-each="accounts">"#,
        r#"<div data-maui-each="accounts">"#,
        "data-maui-each is on a <div>, and it goes on a <template>",
        r#"write `<template data-maui-each="accounts">` around one copy of an item"#,
    );
}

#[test]
fn each_needs_a_list() {
    first(
        r#"<template data-maui-each="accounts">"#,
        r#"<template data-maui-each="message">"#,
        "data-maui-each needs a list, and `message` is Text",
        "point it at a field that is a `List of ...`",
    );
}

#[test]
fn paths_inside_a_list_read_the_item() {
    broken(
        r#"<strong data-maui-text="id"></strong>"#,
        r#"<strong data-maui-text="idd"></strong>"#,
        "data-maui-text reads `idd`, and Account has no field `idd`",
        "did you mean `id`?",
    );
}

#[test]
fn an_item_event_takes_the_item() {
    broken(
        r#"data-maui-event="teller/picked""#,
        r#"data-maui-event="teller/refused""#,
        "this list's items are Account, and teller/refused takes `reason` as Text",
        "make `reason` an Account in teller/refused",
    );
}

#[test]
fn each_over_a_list_without_fields() {
    one(
        with_panels(r#"<body data-maui-presenter="tags"><ul><template data-maui-each="names"><li></li></template></ul>"#),
        "`names` is a list of Text, and items need fields to show",
        "make it a list of a type with fields",
    );
}
