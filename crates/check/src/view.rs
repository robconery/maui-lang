//! Checks a project's own pages against its operations, so a view can't name an operation,
//! a parameter or a piece of screen state that doesn't exist. Every check here is exact.
//!
//! A page is plain HTML. Only `data-maui*` attributes and the `name` of inputs inside a
//! connected form are read; the rest of the page is the author's business.

use crate::ir::*;
use syntax::ast::OpKind;
use syntax::{closest, Diag, Source, Span};

/// One start tag: its name, where it starts, and its attributes with where each starts.
struct Tag {
    name: String,
    span: Span,
    attrs: Vec<(String, String, Span)>,
    closing: bool,
}

impl Tag {
    fn get(&self, name: &str) -> Option<(&str, Span)> {
        self.attrs.iter().find(|(n, _, _)| n == name).map(|(_, v, s)| (v.as_str(), *s))
    }
}

fn pos(text: &str, at: usize) -> Span {
    let before = &text[..at];
    let line = before.matches('\n').count() + 1;
    let col = before.len() - before.rfind('\n').map(|i| i + 1).unwrap_or(0) + 1;
    Span::new(line, col)
}

/// The start and end tags of a page, skipping comments, scripts and styles.
fn tags(text: &str) -> Vec<Tag> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(off) = text[i..].find('<') {
        let start = i + off;
        if text[start..].starts_with("<!--") {
            i = text[start..].find("-->").map(|e| start + e + 3).unwrap_or(text.len());
            continue;
        }
        let mut j = start + 1;
        let closing = b.get(j) == Some(&b'/');
        if closing {
            j += 1;
        }
        let name_start = j;
        while j < b.len() && (b[j].is_ascii_alphanumeric() || b[j] == b'-') {
            j += 1;
        }
        let name = text[name_start..j].to_ascii_lowercase();
        if name.is_empty() {
            i = start + 1;
            continue;
        }
        let mut attrs = Vec::new();
        loop {
            while j < b.len() && b[j].is_ascii_whitespace() {
                j += 1;
            }
            if j >= b.len() || b[j] == b'>' || (b[j] == b'/' && b.get(j + 1) == Some(&b'>')) {
                break;
            }
            let a_start = j;
            while j < b.len() && !b[j].is_ascii_whitespace() && b[j] != b'=' && b[j] != b'>' {
                j += 1;
            }
            let a_name = text[a_start..j].to_ascii_lowercase();
            let mut value = String::new();
            if b.get(j) == Some(&b'=') {
                j += 1;
                match b.get(j) {
                    Some(&q) if q == b'"' || q == b'\'' => {
                        let end = text[j + 1..].find(q as char).map(|e| j + 1 + e).unwrap_or(text.len());
                        value = text[j + 1..end].to_string();
                        j = (end + 1).min(text.len());
                    }
                    _ => {
                        let v_start = j;
                        while j < b.len() && !b[j].is_ascii_whitespace() && b[j] != b'>' {
                            j += 1;
                        }
                        value = text[v_start..j].to_string();
                    }
                }
            }
            if a_name.is_empty() {
                j += 1;
                continue;
            }
            attrs.push((a_name, value, pos(text, a_start)));
        }
        let end = text[j..].find('>').map(|e| j + e + 1).unwrap_or(text.len());
        out.push(Tag {
            name: name.clone(),
            span: pos(text, start),
            attrs,
            closing,
        });
        i = end;
        if !closing && matches!(name.as_str(), "script" | "style" | "textarea" | "title") {
            let close = format!("</{name}");
            i = text[i..].to_ascii_lowercase().find(&close).map(|e| i + e).unwrap_or(text.len());
        }
    }
    out
}

fn op_path(p: &Program, o: &OpInfo) -> String {
    format!("{}/{}", p.mods[o.module].name.to_lowercase(), o.name)
}

fn find_op(p: &Program, path: &str) -> Option<OpId> {
    p.ops.iter().position(|o| op_path(p, o) == path)
}

fn show_ty(p: &Program, t: &Ty) -> String {
    match t {
        Ty::Int => "Int".into(),
        Ty::Bool => "Bool".into(),
        Ty::Text => "Text".into(),
        Ty::Time => "Time".into(),
        Ty::Id => "Id".into(),
        Ty::Wrap(id) | Ty::Record(id) => p.types[*id].name.clone(),
        Ty::Choice(c) => p.choices[*c].cases.join(" | "),
        Ty::Opt(t) => format!("{} or none", show_ty(p, t)),
        Ty::List(t, n) => format!("List of {} up to {n}", show_ty(p, t)),
        Ty::NoneLit | Ty::Unit => "none".into(),
    }
}

/// What an operation hands to `data-maui-then`: a query's result, or a command's saved value.
fn answer_ty(o: &OpInfo) -> Option<Ty> {
    match o.kind {
        OpKind::Query => o.returns.clone(),
        _ => o.owned_param.map(|i| o.params[i].ty.clone()),
    }
}

struct Ctx<'a> {
    p: &'a Program,
    src: &'a Source,
    diags: Vec<Diag>,
    /// Inside `<template data-maui-each>`: the list's item type, which paths read instead of the screen.
    item: Option<TypeId>,
    /// The presenter module and its screen type, once the page names one.
    presenter: Option<(ModId, TypeId)>,
}

impl Ctx<'_> {
    fn err(&mut self, span: Span, msg: String, fix: String) {
        self.diags.push(self.src.error(span, msg, fix));
    }

    fn unknown_op(&mut self, span: Span, attr: &str, path: &str, pick: impl Fn(&OpInfo) -> bool) {
        let names: Vec<String> = self.p.ops.iter().filter(|o| pick(o)).map(|o| op_path(self.p, o)).collect();
        let fix = match closest(path, names.iter().map(|s| s.as_str())) {
            Some(c) => format!("did you mean `{attr}=\"{c}\"`?"),
            None if names.is_empty() => "add the operation to a module first".into(),
            None => format!("use one of: {}", names.join(", ")),
        };
        self.err(span, format!("{attr} names `{path}`, which isn't an operation"), fix);
    }

    /// A presenter query: in the presenter module, a query that takes the screen. Returns the
    /// query and the parameter that isn't the screen, if any.
    fn handler(&mut self, span: Span, attr: &str, path: &str) -> Option<(OpId, Option<usize>)> {
        let Some((pm, screen)) = self.presenter else {
            self.err(
                span,
                format!("{attr} needs a presenter, and this page has none"),
                "add `data-maui-presenter=\"module\"` to the <body>".into(),
            );
            return None;
        };
        let Some(id) = find_op(self.p, path).filter(|&i| self.p.ops[i].module == pm) else {
            let pname = self.p.mods[pm].name.to_lowercase();
            self.unknown_op(span, attr, path, |o| o.module == pm && o.kind == OpKind::Query);
            if !path.starts_with(&format!("{pname}/")) {
                if let Some(d) = self.diags.last_mut() {
                    d.msg = format!(
                        "{attr} names `{path}`, which isn't a query of the presenter {}",
                        self.p.mods[pm].name
                    );
                }
            }
            return None;
        };
        let o = &self.p.ops[id];
        if o.kind != OpKind::Query {
            self.err(
                span,
                format!("`{path}` is a command, and a presenter only has queries"),
                "make it a query that returns the screen".into(),
            );
            return None;
        }
        if !o.reads.is_empty() {
            self.err(
                span,
                format!(
                    "`{path}` reads {}, and a presenter runs in the browser with no ports",
                    o.reads.join(", ")
                ),
                "move the read into an operation the form calls, and hand its answer to the presenter".into(),
            );
            return None;
        }
        let screen_ty = Ty::Record(screen);
        if o.returns.as_ref() != Some(&screen_ty) {
            let name = &self.p.types[screen].name;
            self.err(
                span,
                format!("`{path}` doesn't return the screen, {name}"),
                format!("give it `returns {name}`"),
            );
            return None;
        }
        let others: Vec<usize> = (0..o.params.len()).filter(|&i| o.params[i].ty != screen_ty).collect();
        if others.len() > 1 {
            self.err(
                span,
                format!(
                    "`{path}` takes {} values besides the screen, and a page can hand it one",
                    others.len()
                ),
                "take the screen and at most one other value".into(),
            );
            return None;
        }
        Some((id, others.first().copied()))
    }

    /// A path into the screen, such as `account.balance`. Returns the type at the end.
    fn screen_path(&mut self, span: Span, attr: &str, path: &str) -> Option<Ty> {
        let (_, screen) = self.presenter?;
        let mut t = Ty::Record(self.item.unwrap_or(screen));
        let mut walked = Vec::new();
        for part in path.split('.') {
            let inner = match &t {
                Ty::Opt(x) => x.as_ref().clone(),
                x => x.clone(),
            };
            let Ty::Record(id) = inner else {
                self.err(
                    span,
                    format!("{attr} reads `{path}`, but `{}` has no fields", walked.join(".")),
                    "end the path at a field that exists".into(),
                );
                return None;
            };
            let fields = self.p.fields(id);
            let Some((_, ft)) = fields.iter().find(|(n, _)| n == part) else {
                let names: Vec<&str> = fields.iter().map(|(n, _)| n.as_str()).collect();
                let at = if walked.is_empty() {
                    self.p.types[id].name.clone()
                } else {
                    walked.join(".")
                };
                let fix = match closest(part, names.iter().copied()) {
                    Some(c) => format!(
                        "did you mean `{}`?",
                        walked.iter().map(|s: &String| s.as_str()).chain([c]).collect::<Vec<_>>().join(".")
                    ),
                    None => format!("use one of the fields of {at}: {}", names.join(", ")),
                };
                self.err(span, format!("{attr} reads `{path}`, and {at} has no field `{part}`"), fix);
                return None;
            };
            t = ft.clone();
            walked.push(part.to_string());
        }
        Some(t)
    }
}

/// The presenter module a page names, if it names one that exists.
pub fn presenter(p: &Program, src: &Source) -> Option<ModId> {
    let all = tags(&src.text);
    let (name, _) = all.iter().find_map(|t| t.get("data-maui-presenter"))?;
    p.mods.iter().position(|m| m.name.eq_ignore_ascii_case(name))
}

/// Checks one page. `pages` errors are ordinary diagnostics: they point at the HTML line.
pub fn check_page(p: &Program, src: &Source) -> Vec<Diag> {
    let mut cx = Ctx {
        p,
        src,
        diags: Vec::new(),
        item: None,
        presenter: None,
    };
    let all = tags(&src.text);

    // The presenter comes first, wherever it sits, since every binding reads its screen.
    if let Some(t) = all.iter().find(|t| t.get("data-maui-presenter").is_some()) {
        let (name, span) = t.get("data-maui-presenter").unwrap();
        let module = p.mods.iter().position(|m| m.name.eq_ignore_ascii_case(name));
        let start = module.and_then(|m| p.ops.iter().find(|o| o.module == m && o.name == "start" && o.kind == OpKind::Query));
        match (module, start) {
            (None, _) => {
                let lower: Vec<String> = p.mods.iter().map(|m| m.name.to_lowercase()).collect();
                let fix = match closest(&name.to_lowercase(), lower.iter().map(|s| s.as_str())) {
                    Some(c) => format!("did you mean `data-maui-presenter=\"{c}\"`?"),
                    None => "write a module for the screen and name it here".into(),
                };
                cx.err(span, format!("data-maui-presenter names `{name}`, which isn't a module"), fix);
            }
            (Some(m), None) => cx.err(
                span,
                format!("the presenter {} has no `start` query", p.mods[m].name),
                "add `query start` that returns the first screen".into(),
            ),
            (Some(m), Some(o)) if !o.reads.is_empty() => cx.err(
                span,
                format!(
                    "{}.start reads {}, and a presenter runs in the browser with no ports",
                    p.mods[m].name,
                    o.reads.join(", ")
                ),
                "build the first screen from nothing, and load data with a form".into(),
            ),
            (Some(m), Some(o)) => match (&o.returns, o.params.is_empty()) {
                (Some(Ty::Record(id)), true) => cx.presenter = Some((m, *id)),
                (_, false) => cx.err(
                    span,
                    format!("{}.start takes parameters", p.mods[m].name),
                    "make `start` take nothing: it builds the first screen".into(),
                ),
                _ => cx.err(
                    span,
                    format!("{}.start doesn't return a record", p.mods[m].name),
                    "return the screen's type, with its fields".into(),
                ),
            },
        }
    }

    // The form being read, with the inputs seen so far.
    let mut form: Option<(OpId, Span, Vec<String>)> = None;
    for t in &all {
        if t.closing && t.name == "template" {
            cx.item = None;
        }
        if t.closing {
            if t.name == "form" {
                if let Some((id, span, names)) = form.take() {
                    let o = &p.ops[id];
                    for prm in &o.params {
                        let sent = names.iter().any(|n| {
                            let head = n.split('.').next().unwrap_or("");
                            head == prm.name || prm.label.as_deref() == Some(head)
                        });
                        if !sent && !matches!(prm.ty, Ty::Opt(_)) {
                            cx.err(
                                span,
                                format!("this form calls {} but sends no `{}`", op_path(p, o), prm.name),
                                match &prm.ty {
                                    Ty::Record(rid) => format!(
                                        "add `<input name=\"{}.{}\">`",
                                        prm.name,
                                        p.fields(*rid).first().map(|f| f.0.as_str()).unwrap_or("id")
                                    ),
                                    _ => format!("add `<input name=\"{}\">`", prm.name),
                                },
                            );
                        }
                    }
                }
            }
            continue;
        }
        if let Some((path, span)) = t.get("data-maui") {
            match find_op(p, path) {
                None => cx.unknown_op(span, "data-maui", path, |_| true),
                Some(id) if t.name == "form" => {
                    form = Some((id, t.span, Vec::new()));
                    let answer = answer_ty(&p.ops[id]);
                    if let Some((h, span)) = t.get("data-maui-then") {
                        if let Some((hid, other)) = cx.handler(span, "data-maui-then", h) {
                            let want = other.map(|i| p.ops[hid].params[i].ty.clone());
                            if let (Some(want), Some(got)) = (&want, &answer) {
                                // A value fits where the same value or none is expected.
                                if want != got && *want != Ty::Opt(Box::new(got.clone())) {
                                    let prm = &p.ops[hid].params[other.unwrap()];
                                    cx.err(
                                        span,
                                        format!(
                                            "{path} answers with {}, and {h} takes `{}` as {}",
                                            show_ty(p, got),
                                            prm.name,
                                            show_ty(p, want)
                                        ),
                                        format!("make `{}` a {} in {h}", prm.name, show_ty(p, got)),
                                    );
                                }
                            }
                        }
                    }
                    if let Some((h, span)) = t.get("data-maui-else") {
                        if let Some((hid, other)) = cx.handler(span, "data-maui-else", h) {
                            let ok = other.map(|i| p.ops[hid].params[i].ty == Ty::Text).unwrap_or(true);
                            if !ok {
                                cx.err(
                                    span,
                                    format!("{h} gets the `because` reason, which is Text"),
                                    "take the reason as `reason is Text`".into(),
                                );
                            }
                        }
                    }
                }
                Some(_) => cx.err(
                    t.span,
                    format!("data-maui is on a <{}>, and it only connects forms", t.name),
                    "put it on a <form>, or call `Maui.call` from a script".into(),
                ),
            }
        }
        if let Some((path, span)) = t.get("data-maui-each") {
            if t.name != "template" {
                cx.err(
                    span,
                    format!("data-maui-each is on a <{}>, and it goes on a <template>", t.name),
                    format!("write `<template data-maui-each=\"{path}\">` around one copy of an item"),
                );
            } else if cx.presenter.is_none() {
                cx.err(
                    span,
                    "data-maui-each reads the screen, and this page has no presenter".into(),
                    "add `data-maui-presenter=\"module\"` to the <body>".into(),
                );
            } else if let Some(ty) = cx.screen_path(span, "data-maui-each", path) {
                let inner = match ty {
                    Ty::Opt(x) => *x,
                    x => x,
                };
                match inner {
                    Ty::List(item, _) => match *item {
                        Ty::Record(rid) => cx.item = Some(rid),
                        other => cx.err(
                            span,
                            format!("`{path}` is a list of {}, and items need fields to show", show_ty(p, &other)),
                            "make it a list of a type with fields".into(),
                        ),
                    },
                    other => cx.err(
                        span,
                        format!("data-maui-each needs a list, and `{path}` is {}", show_ty(p, &other)),
                        "point it at a field that is a `List of ...`".into(),
                    ),
                }
            }
        }
        if let Some((h, span)) = t.get("data-maui-event") {
            let item = cx.item;
            match (cx.handler(span, "data-maui-event", h), item) {
                (Some((hid, Some(i))), Some(rid)) => {
                    let prm = &p.ops[hid].params[i];
                    if prm.ty != Ty::Record(rid) {
                        cx.err(
                            span,
                            format!(
                                "this list's items are {}, and {h} takes `{}` as {}",
                                p.types[rid].name,
                                prm.name,
                                show_ty(p, &prm.ty)
                            ),
                            format!("make `{}` a {} in {h}", prm.name, p.types[rid].name),
                        );
                    }
                }
                (Some((_, Some(_))), None) => cx.err(
                    span,
                    format!("{h} takes a value besides the screen, and a button has none to give"),
                    "make it take only the screen, or put the button in a `<template data-maui-each>`".into(),
                ),
                _ => {}
            }
        }
        for attr in ["data-maui-text", "data-maui-value", "data-maui-mark"] {
            if let Some((path, span)) = t.get(attr) {
                if cx.presenter.is_none() {
                    cx.err(
                        span,
                        format!("{attr} reads the screen, and this page has no presenter"),
                        "add `data-maui-presenter=\"module\"` to the <body>".into(),
                    );
                } else {
                    cx.screen_path(span, attr, path);
                }
            }
        }
        if let Some((rule, span)) = t.get("data-maui-show") {
            if cx.presenter.is_none() {
                cx.err(
                    span,
                    "data-maui-show reads the screen, and this page has no presenter".into(),
                    "add `data-maui-presenter=\"module\"` to the <body>".into(),
                );
            } else {
                let rule = rule.trim_start_matches('!');
                let (path, case) = match rule.split_once(':') {
                    Some((a, b)) => (a, Some(b)),
                    None => (rule, None),
                };
                if let (Some(ty), Some(case)) = (cx.screen_path(span, "data-maui-show", path), case) {
                    let inner = match ty {
                        Ty::Opt(x) => *x,
                        x => x,
                    };
                    match inner {
                        Ty::Choice(c) if !p.choices[c].cases.iter().any(|x| x == case) => {
                            let cases = &p.choices[c].cases;
                            cx.err(
                                span,
                                format!("`{path}` is never `{case}`"),
                                format!("use one of: {}", cases.join(", ")),
                            );
                        }
                        Ty::Choice(_) => {}
                        other => cx.err(
                            span,
                            format!("`{path}:{case}` matches a case, and `{path}` is {}", show_ty(p, &other)),
                            format!("write `data-maui-show=\"{path}\"` to show it while it is set"),
                        ),
                    }
                }
            }
        }
        if let Some((id, _, names)) = form.as_mut() {
            let skipped = t.get("disabled").is_some()
                || matches!(
                    t.get("type").map(|(v, _)| v.to_ascii_lowercase()).as_deref(),
                    Some("submit" | "button" | "reset")
                );
            if matches!(t.name.as_str(), "input" | "select" | "textarea") && !skipped {
                if let Some((name, span)) = t.get("name") {
                    let head = name.split('.').next().unwrap_or("").to_string();
                    let o = &p.ops[*id];
                    if !o
                        .params
                        .iter()
                        .any(|prm| prm.name == head || prm.label.as_deref() == Some(head.as_str()))
                    {
                        let names: Vec<&str> = o.params.iter().map(|prm| prm.name.as_str()).collect();
                        let fix = match closest(&head, names.iter().copied()) {
                            Some(c) => format!("did you mean `name=\"{c}\"`?"),
                            None if names.is_empty() => "remove the input".into(),
                            None => format!("name it one of: {}", names.join(", ")),
                        };
                        cx.err(span, format!("{} has no parameter `{head}`", op_path(p, o)), fix);
                    } else if let Some(prm) = o
                        .params
                        .iter()
                        .find(|prm| prm.name == head || prm.label.as_deref() == Some(head.as_str()))
                    {
                        // Every part after the parameter has to be a field of the record before it.
                        let mut ty = prm.ty.clone();
                        let mut walked = head.clone();
                        for part in name.split('.').skip(1) {
                            let inner = match &ty {
                                Ty::Opt(x) => x.as_ref().clone(),
                                x => x.clone(),
                            };
                            let Ty::Record(rid) = inner else {
                                cx.err(
                                    span,
                                    format!("`{walked}` has no fields, so `{name}` can't be sent"),
                                    format!("name the input `{walked}`"),
                                );
                                break;
                            };
                            let fields = p.fields(rid);
                            let Some((_, ft)) = fields.iter().find(|(n, _)| n == part) else {
                                let names: Vec<&str> = fields.iter().map(|(n, _)| n.as_str()).collect();
                                let fix = match closest(part, names.iter().copied()) {
                                    Some(c) => format!("did you mean `name=\"{walked}.{c}\"`?"),
                                    None => format!("use one of the fields of {}: {}", p.types[rid].name, names.join(", ")),
                                };
                                cx.err(
                                    span,
                                    format!("{} has no field `{part}`, so `{name}` can't be sent", p.types[rid].name),
                                    fix,
                                );
                                break;
                            };
                            ty = ft.clone();
                            walked = format!("{walked}.{part}");
                        }
                    }
                    names.push(name.to_string());
                }
            }
        }
    }
    cx.diags
}
