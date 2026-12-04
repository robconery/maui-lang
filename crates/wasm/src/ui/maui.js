// maui.js: connects plain HTML forms to a Maui app. No dependencies, no build step.
//
//   <form data-maui="account/withdraw">
//     <input name="amount" type="number">
//     <input name="from.id">
//     <button>Withdraw</button>
//     <p data-maui-reason></p>      the `because` reason when a `requires` line says no
//     <output data-maui-result></output>
//   </form>
//
// An input's name is the parameter name, with dots for fields inside a record.
// The form's data-maui-state goes idle, sending, then ok, rejected or error, and the form
// fires a `maui:done` event, so a person, a test or an agent can wait for the answer.
// Scripts can call an operation directly: `await Maui.call("account/withdraw", {...})`.
//
// Pages with a presenter (model, view, presenter):
//   The model is the app's modules. The presenter is a module of pure queries that own the
//   screen's state. The view is this HTML: it shows the state and names events, nothing more.
//
//   <body data-maui-presenter="teller">          runs `Teller.start` for the first state
//   <p data-maui-text="message"></p>             shows a field of the state
//   <div data-maui-show="account">               shown while a field is set; "tone:bad" matches
//                                                a case, "!account" turns it around
//   <p data-maui-mark="tone">                    copies a field to data-tone="...", for CSS
//   <input name="account.id" data-maui-value="account.id">   fills an input from the state
//   <form data-maui="account/deposit" data-maui-then="teller/saved" data-maui-else="teller/refused">
//                                                after the call, the presenter gets the answer
//                                                (or the `because` reason) and the state
//   <button data-maui-event="teller/start">      runs a presenter query with just the state
//   <template data-maui-each="accounts">         one copy per item of a list in the state; inside,
//                                                paths read the item, and data-maui-event hands
//                                                the item to the presenter
//   <form data-maui="account/everyone" data-maui-auto ...>
//                                                sent when the page opens and after every change
//
// Presenter queries run in this tab, in the same compiled WebAssembly the Worker runs, so a
// screen change never waits on the network. `maui check` runs their examples in Wasmtime.

function transport() {
  // `maui dev` runs the Worker's own host in the tab and sets this before maui.js loads.
  return window.__mauiTransport || Promise.resolve((req) => fetch(req));
}

export async function call(op, args) {
  const send = await transport();
  const request = () =>
    send(
      new Request(new URL("/" + op.replace(/^\//, ""), location.href), {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify(args),
      })
    );
  // 409: another request changed a row this one read, and nothing was saved, so sending it
  // again is safe. Twice more at most.
  let res = await request();
  for (let i = 0; i < 2 && res.status === 409; i++) res = await request();
  let body;
  try {
    body = await res.json();
  } catch {
    body = { error: `the app answered ${res.status} without JSON` };
  }
  const state = res.ok ? "ok" : res.status === 422 ? "rejected" : "error";
  return { state, status: res.status, body };
}

function value(el) {
  const type = el.dataset.mauiType || (el.type === "number" ? "int" : el.type === "checkbox" ? "bool" : "text");
  const raw = el.value;
  switch (type) {
    case "bool":
      return el.checked;
    case "int":
      return raw === "" ? undefined : Number(raw);
    case "time":
      return raw === "" ? undefined : Date.parse(raw);
    case "json":
      return raw.trim() === "" ? [] : JSON.parse(raw);
    case "choice":
      return raw === "" ? undefined : raw;
    default:
      return raw;
  }
}

// The JSON body for a form: `from.id` becomes {"from": {"id": ...}}.
export function collect(form) {
  const out = {};
  for (const el of form.elements) {
    if (!el.name || el.disabled || el.type === "submit" || el.type === "button") continue;
    const v = value(el);
    if (v === undefined) continue;
    const path = el.name.split(".");
    let at = out;
    for (const key of path.slice(0, -1)) at = at[key] = at[key] && typeof at[key] === "object" ? at[key] : {};
    at[path[path.length - 1]] = v;
  }
  return out;
}

function render(v) {
  if (v === null || v === undefined) {
    const s = document.createElement("span");
    s.textContent = "none";
    return s;
  }
  if (Array.isArray(v)) {
    const ol = document.createElement("ol");
    for (const item of v) {
      const li = document.createElement("li");
      li.append(render(item));
      ol.append(li);
    }
    if (v.length === 0) ol.textContent = "empty";
    return ol;
  }
  if (typeof v === "object") {
    const dl = document.createElement("dl");
    for (const [k, x] of Object.entries(v)) {
      dl.append(Object.assign(document.createElement("dt"), { textContent: k }));
      const dd = document.createElement("dd");
      dd.append(render(x));
      dl.append(dd);
    }
    return dl;
  }
  return document.createTextNode(String(v));
}

function slot(form, attr, tag, cls) {
  let el = form.querySelector(`[${attr}]`);
  if (!el) {
    el = document.createElement(tag);
    el.setAttribute(attr, "");
    el.className = cls;
    form.append(el);
  }
  return el;
}

// ---- presenter ----

let local;
function localHost() {
  local ||= (async () => {
    const [{ createHost }, wasmModule, schema] = await Promise.all([
      import("/_maui/host.js"),
      WebAssembly.compileStreaming(fetch("/_maui/app.wasm")),
      fetch("/_maui/schema.json").then((r) => r.json()),
    ]);
    return { host: createHost(wasmModule, schema), schema };
  })();
  return local;
}

let screen = null;
let stateType = null;

function opInfo(schema, op) {
  const [mod, name] = op.split("/");
  return schema.ops.find((o) => o.module.toLowerCase() === mod && o.name === name);
}

// Runs a presenter query: the screen goes to the parameter of the screen's type, the answer
// to the other one. The result is the new screen. Queries run one at a time, in order, so
// each one sees the screen the one before it made.
let queue = Promise.resolve();
export function present(op, answer) {
  const next = queue.then(() => step(op, answer));
  queue = next.catch(() => {});
  return next;
}

async function step(op, answer) {
  const { host, schema } = await localHost();
  const info = opInfo(schema, op);
  if (!info) throw new Error(`no presenter query ${op}`);
  if (stateType === null && info.returns && info.returns.kind === "record") stateType = info.returns.id;
  const args = {};
  for (const p of info.params) args[p.name] = p.type.kind === "record" && p.type.id === stateType ? screen : answer;
  const res = await host.fetch(
    new Request(new URL("/" + op, location.href), { method: "POST", body: JSON.stringify(args) }),
    {}
  );
  const body = await res.json();
  if (!res.ok) throw new Error(`${op}: ${body.reason || body.error}`);
  screen = body.result;
  show();
  return screen;
}

function at(path) {
  let v = screen;
  for (const k of path.split(".")) v = v === null || v === undefined ? undefined : v[k];
  return v;
}

function truthy(v) {
  return !(v === null || v === undefined || v === false || v === "" || (Array.isArray(v) && v.length === 0));
}

// Fills the bindings under `root` from `value`, leaving list items to their own pass.
function bind(root, value, own) {
  const get = (path) => {
    let v = value;
    for (const k of path.split(".")) v = v === null || v === undefined ? undefined : v[k];
    return v;
  };
  const all = (sel) => {
    const found = [...root.querySelectorAll(sel)];
    if (own && root.matches(sel)) found.unshift(root);
    return found.filter((el) => (el.closest("[data-maui-item]") || null) === own);
  };
  for (const el of all("[data-maui-text]")) {
    const v = get(el.dataset.mauiText);
    el.textContent = v === null || v === undefined ? "" : String(v);
  }
  for (const el of all("[data-maui-show]")) {
    let rule = el.dataset.mauiShow;
    const not = rule.startsWith("!");
    if (not) rule = rule.slice(1);
    const [path, want] = rule.split(":");
    const v = get(path);
    const on = want === undefined ? truthy(v) : String(v) === want;
    el.hidden = not ? on : !on;
  }
  for (const el of all("[data-maui-mark]")) {
    const path = el.dataset.mauiMark;
    el.setAttribute("data-" + path.split(".").pop(), String(get(path) ?? "none"));
  }
  for (const el of all("[data-maui-value]")) {
    const v = get(el.dataset.mauiValue);
    if (el.type === "checkbox") el.checked = v === true;
    else el.value = v === null || v === undefined ? "" : String(v);
  }
}

function show() {
  const root = document.querySelector("[data-maui-presenter]");
  if (root) root.dataset.mauiScreen = JSON.stringify(screen);
  bind(document, screen, null);
  for (const tpl of document.querySelectorAll("template[data-maui-each]")) {
    const items = at(tpl.dataset.mauiEach) || [];
    for (const old of tpl.parentNode.querySelectorAll(`[data-maui-item="${tpl.dataset.mauiEach}"]`)) old.remove();
    for (const item of items) {
      const frag = tpl.content.cloneNode(true);
      for (const el of frag.children) {
        el.setAttribute("data-maui-item", tpl.dataset.mauiEach);
        bind(el, item, el);
        wire(el);
        for (const ev of [el, ...el.querySelectorAll("[data-maui-event]")]) {
          if (!ev.dataset || !ev.dataset.mauiEvent) continue;
          ev.addEventListener("click", (e) => {
            e.preventDefault();
            present(ev.dataset.mauiEvent, item).catch((err) => console.error(err));
          });
          ev.dataset.mauiWired = "true";
        }
      }
      tpl.before(frag);
    }
  }
  document.dispatchEvent(new CustomEvent("maui:screen", { detail: screen }));
  // An automatic form whose inputs show screen values is sent again when the screen changes
  // them, as when a picked row's id fills it. Not while it is hidden.
  for (const f of document.querySelectorAll("form[data-maui][data-maui-auto]")) {
    if (f.parentElement.closest("[hidden]") || !f.querySelector("[data-maui-value]")) continue;
    if (f.dataset.mauiSent !== undefined && f.dataset.mauiSent !== JSON.stringify(collect(f))) f.requestSubmit();
  }
}

async function submit(form, event) {
  event.preventDefault();
  const op = form.dataset.maui;
  const reason = slot(form, "data-maui-reason", "p", "maui-reason");
  const result = slot(form, "data-maui-result", "output", "maui-result");
  reason.hidden = true;
  result.hidden = true;
  form.dataset.mauiState = "sending";
  // An input marked data-maui-new gets a fresh id each time its form is sent.
  for (const el of form.querySelectorAll("[data-maui-new]")) el.value = crypto.randomUUID();
  const sent = JSON.stringify(collect(form));
  form.dataset.mauiSent = sent;
  let answer;
  try {
    answer = await call(op, collect(form));
  } catch (e) {
    answer = { state: "error", status: 0, body: { error: String(e.message || e) } };
  }
  // An automatic form sent again before this answer came back drops this one, so a late
  // answer for the run picked before can't show under the run picked now.
  if ("mauiAuto" in form.dataset && form.dataset.mauiSent !== sent) return;
  const { state, body } = answer;
  form.dataset.mauiState = state;
  if (state === "ok") {
    const shown = "result" in body ? body.result : Object.values(body).find((x) => x !== true);
    result.replaceChildren(render(shown));
    result.dataset.mauiAnswer = JSON.stringify(shown ?? null);
    result.hidden = false;
  } else {
    reason.textContent = state === "rejected" ? body.reason : body.fix ? `${body.error}. ${body.fix}` : body.error;
    reason.hidden = false;
  }
  const next = state === "ok" ? form.dataset.mauiThen : state === "rejected" ? form.dataset.mauiElse : null;
  if (next) {
    if (state === "ok") form.reset();
    const value = "result" in body ? body.result : Object.values(body).find((x) => x !== true);
    try {
      await present(next, state === "ok" ? value : body.reason);
      // The presenter shows the outcome, so the form's own notes stay out of the way.
      reason.hidden = true;
      result.hidden = true;
    } catch (e) {
      form.dataset.mauiState = "error";
      reason.textContent = String(e.message || e);
      reason.hidden = false;
    }
  }
  form.dispatchEvent(new CustomEvent("maui:done", { bubbles: true, detail: { op, ...answer, screen } }));
  // A change may have touched what the page lists, so the automatic forms run again.
  if (state === "ok" && body.ok === true && !("mauiAuto" in form.dataset)) refresh();
}

function refresh() {
  for (const f of document.querySelectorAll("form[data-maui][data-maui-auto]")) f.requestSubmit();
}

function wire(root = document) {
  const forms = [...root.querySelectorAll("form[data-maui]")];
  if (root.matches && root.matches("form[data-maui]")) forms.unshift(root);
  for (const form of forms) {
    if (form.dataset.mauiWired) continue;
    form.dataset.mauiWired = "true";
    form.dataset.mauiState ||= "idle";
    form.addEventListener("submit", (e) => submit(form, e));
  }
  for (const el of root.querySelectorAll("[data-maui-event]")) {
    if (el.dataset.mauiWired || el.closest("[data-maui-item]")) continue;
    el.dataset.mauiWired = "true";
    el.addEventListener("click", (e) => {
      e.preventDefault();
      // Back to the first screen: what the page lists is loaded again, as when it opened.
      const op = el.dataset.mauiEvent;
      present(op).then(() => op.endsWith("/start") && refresh(), (err) => console.error(err));
    });
  }
}

window.Maui = { call, collect, wire, present, get screen() { return screen; } };
wire();
const presenter = document.querySelector("[data-maui-presenter]");
if (presenter) present(presenter.dataset.mauiPresenter.toLowerCase() + "/start").then(refresh, (err) => console.error(err));
else refresh();
