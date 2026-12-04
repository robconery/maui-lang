//! The pages a Maui app serves: one generated page with a form for every operation,
//! plus `maui.js`, a small dependency-free script that sends those forms to the Worker
//! and shows the answer. People who write their own HTML use the same attributes.
//!
//! Every element the script or a browser check needs carries a stable `data-maui-*`
//! attribute, so an agent, a test or a person can find it without reading the layout.

use check::ir::*;
use syntax::ast::OpKind;

pub const MAUI_JS: &str = include_str!("ui/maui.js");
pub const MAUI_CSS: &str = include_str!("ui/maui.css");
pub const DEV_JS: &str = include_str!("ui/dev.js");

/// A file served by the app: its path, its content type and its bytes.
pub struct Asset {
    pub path: String,
    pub content_type: &'static str,
    pub body: Vec<u8>,
}

/// The content type for a file the app serves, or None for a file it won't serve.
pub fn content_type(path: &str) -> Option<&'static str> {
    let ext = path.rsplit('.').next().unwrap_or("");
    Some(match ext {
        "html" => "text/html; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "js" => "text/javascript; charset=utf-8",
        "json" => "application/json; charset=utf-8",
        "svg" => "image/svg+xml",
        "txt" => "text/plain; charset=utf-8",
        _ => return None,
    })
}

/// The generated page and the scripts. Files the project writes in `pages/` are added
/// after these and win: a hand-written `pages/index.html` replaces the generated one,
/// which stays reachable at `/_maui/index.html`.
pub fn assets(p: &Program, title: &str, pages: &[(String, Vec<u8>)]) -> Vec<Asset> {
    let generated = page(p, title).into_bytes();
    let mut out = vec![
        Asset {
            path: "/_maui/index.html".into(),
            content_type: "text/html; charset=utf-8",
            body: generated.clone(),
        },
        Asset {
            path: "/index.html".into(),
            content_type: "text/html; charset=utf-8",
            body: generated,
        },
        Asset {
            path: "/maui.js".into(),
            content_type: "text/javascript; charset=utf-8",
            body: MAUI_JS.into(),
        },
        Asset {
            path: "/maui.css".into(),
            content_type: "text/css; charset=utf-8",
            body: MAUI_CSS.into(),
        },
    ];
    for (path, body) in pages {
        let Some(ct) = content_type(path) else { continue };
        let path = format!("/{}", path.trim_start_matches('/'));
        out.retain(|a| a.path != path);
        out.push(Asset {
            path,
            content_type: ct,
            body: body.clone(),
        });
    }
    out
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// `can_withdraw` reads as "Can withdraw" on a button.
fn words(name: &str) -> String {
    let s = name.replace('_', " ");
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => s,
    }
}

/// The generated page: one section per module, one form per operation, in source order.
pub fn page(p: &Program, title: &str) -> String {
    let mut h = String::new();
    h.push_str(&format!(
        "<!doctype html>\n<html lang=\"en\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>{}</title>\n<link rel=\"stylesheet\" href=\"/maui.css\">\n<script type=\"module\" src=\"/maui.js\"></script>\n</head>\n<body>\n<header class=\"maui-top\">\n<h1>{}</h1>\n<nav>\n",
        esc(title),
        esc(title)
    ));
    for m in &p.mods {
        if p.ops.iter().any(|o| p.mods[o.module].name == m.name) {
            h.push_str(&format!("<a href=\"#{}\">{}</a>\n", m.name.to_lowercase(), esc(&m.name)));
        }
    }
    h.push_str("</nav>\n</header>\n<main>\n");
    for (mi, m) in p.mods.iter().enumerate() {
        let ops: Vec<&OpInfo> = p.ops.iter().filter(|o| o.module == mi).collect();
        if ops.is_empty() {
            continue;
        }
        let id = m.name.to_lowercase();
        h.push_str(&format!(
            "<section id=\"{id}\" data-maui-module=\"{}\">\n<h2>{}</h2>\n",
            esc(&m.name),
            esc(&m.name)
        ));
        for (oi, o) in p.ops.iter().enumerate().filter(|(_, o)| o.module == mi) {
            form(p, oi, o, &mut h);
        }
        h.push_str("</section>\n");
    }
    h.push_str("</main>\n<footer class=\"maui-foot\">Built by maui from the module source. Every rule runs in the compiled WebAssembly, not in this page.</footer>\n</body>\n</html>\n");
    h
}

fn form(p: &Program, oi: OpId, o: &OpInfo, h: &mut String) {
    let module = p.mods[o.module].name.to_lowercase();
    let call = format!("{module}/{}", o.name);
    let kind = if o.kind == OpKind::Query { "query" } else { "command" };
    h.push_str(&format!(
        "<form id=\"{module}-{}\" class=\"maui-op\" data-maui=\"{call}\" data-maui-kind=\"{kind}\" data-maui-state=\"idle\">\n<h3><span class=\"maui-kind\">{kind}</span> {}</h3>\n",
        o.name.replace('_', "-"),
        esc(&o.name)
    ));
    let reasons: Vec<String> = (0..o.requires.len())
        .filter(|k| matches!(o.because.get(*k), Some(Some(_))))
        .map(|k| crate::codegen::req_reason(p, oi, k))
        .collect();
    if !reasons.is_empty() {
        h.push_str("<ul class=\"maui-rules\" aria-label=\"Says no when\">\n");
        for r in reasons {
            h.push_str(&format!("<li data-maui-rule>{}</li>\n", esc(&r)));
        }
        h.push_str("</ul>\n");
    }
    for prm in &o.params {
        let label = match &prm.label {
            Some(l) => format!("{l}: {}", prm.name),
            None => prm.name.clone(),
        };
        field(p, &prm.name, &label, &prm.ty, h, 0);
    }
    h.push_str(&format!(
        "<button type=\"submit\" data-maui-submit>{}</button>\n<p class=\"maui-reason\" data-maui-reason role=\"alert\" hidden></p>\n<output class=\"maui-result\" data-maui-result hidden></output>\n</form>\n",
        esc(&words(&o.name))
    ));
}

fn type_name(p: &Program, t: &Ty) -> String {
    match t {
        Ty::Int => "Int".into(),
        Ty::Bool => "Bool".into(),
        Ty::Text => "Text".into(),
        Ty::Time => "Time".into(),
        Ty::Id => "Id".into(),
        Ty::Wrap(id) | Ty::Record(id) => p.types[*id].name.clone(),
        Ty::Choice(c) => p.choices[*c].cases.join(" | "),
        Ty::Opt(t) => format!("{} or none", type_name(p, t)),
        Ty::List(t, n) => format!("List of {} up to {n}", type_name(p, t)),
        Ty::NoneLit | Ty::Unit => "none".into(),
    }
}

/// One input for a value of type `t`, named by its dotted path in the JSON body.
fn field(p: &Program, path: &str, label: &str, t: &Ty, h: &mut String, depth: usize) {
    let (inner, optional) = match t {
        Ty::Opt(inner) => (inner.as_ref(), true),
        t => (t, false),
    };
    let req = if optional { "" } else { " required" };
    let attrs = format!("name=\"{}\" data-maui-param=\"{}\"", esc(path), esc(path));
    let hint = esc(&type_name(p, t));
    let wrap = |input: String| {
        format!(
            "<label class=\"maui-field\"><span>{} <small>{hint}</small></span>{input}</label>\n",
            esc(label)
        )
    };
    match inner {
        Ty::Int => h.push_str(&wrap(format!("<input type=\"number\" step=\"1\" {attrs} data-maui-type=\"int\"{req}>"))),
        Ty::Wrap(id) => match &p.types[*id].kind {
            TypeKind::Wrap(Ty::Int) => {
                h.push_str(&wrap(format!("<input type=\"number\" step=\"1\" {attrs} data-maui-type=\"int\"{req}>")))
            }
            _ => h.push_str(&wrap(format!("<input type=\"text\" {attrs} data-maui-type=\"text\"{req}>"))),
        },
        Ty::Text | Ty::Id => h.push_str(&wrap(format!("<input type=\"text\" {attrs} data-maui-type=\"text\"{req}>"))),
        Ty::Time => h.push_str(&wrap(format!("<input type=\"datetime-local\" {attrs} data-maui-type=\"time\"{req}>"))),
        Ty::Bool => h.push_str(&format!(
            "<label class=\"maui-field maui-check\"><input type=\"checkbox\" {attrs} data-maui-type=\"bool\"><span>{} <small>{hint}</small></span></label>\n",
            esc(label)
        )),
        Ty::Choice(c) => {
            let mut s = format!("<select {attrs} data-maui-type=\"choice\"{req}>");
            if optional {
                s.push_str("<option value=\"\">none</option>");
            }
            for case in &p.choices[*c].cases {
                s.push_str(&format!("<option>{}</option>", esc(case)));
            }
            s.push_str("</select>");
            h.push_str(&wrap(s));
        }
        Ty::Record(id) if depth < 3 => {
            let TypeKind::Record(fields) = &p.types[*id].kind else { return };
            h.push_str(&format!(
                "<fieldset class=\"maui-record\" data-maui-record=\"{}\"><legend>{} <small>{}</small></legend>\n",
                esc(path),
                esc(label),
                esc(&p.types[*id].name)
            ));
            for (name, ft) in fields {
                field(p, &format!("{path}.{name}"), name, ft, h, depth + 1);
            }
            h.push_str("</fieldset>\n");
        }
        _ => h.push_str(&wrap(format!(
            "<textarea rows=\"3\" {attrs} data-maui-type=\"json\" placeholder=\"[]\"></textarea>"
        ))),
    }
}
