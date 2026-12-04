// selftest.js: `maui check` only. Loaded first on each page when the check opens it in headless
// Chrome. It keeps one element up to date with what went wrong; Chrome prints the page when it
// goes quiet, and the check reads that element. It never clicks or sends anything.
const problems = [];
let answered = 0;
const note = (text) => {
  if (!problems.includes(text)) problems.push(text);
  write();
};
window.addEventListener("error", (e) => note("script error: " + e.message));
window.addEventListener("unhandledrejection", (e) => note("script error: " + ((e.reason && e.reason.message) || e.reason)));
const error = console.error.bind(console);
console.error = (...args) => {
  note("script error: " + args.map((a) => (a && a.message) || String(a)).join(" "));
  error(...args);
};

function write() {
  if (!document.body) return;
  let el = document.querySelector("pre[data-maui-selftest]");
  if (!el) {
    el = document.createElement("pre");
    el.hidden = true;
    document.body.append(el);
  }
  const found = [...problems];
  const presenter = document.querySelector("[data-maui-presenter]");
  const screen = window.Maui && window.Maui.screen;
  let waiting = presenter && !screen ? "the presenter's start query never finished" : null;
  for (const f of document.querySelectorAll("form[data-maui][data-maui-auto]")) {
    const state = f.dataset.mauiState;
    if (state === "error") {
      const r = f.querySelector("[data-maui-reason]");
      found.push(`${f.dataset.maui} failed when the page opened: ${r ? r.textContent : "no answer"}`);
    } else if (state !== "ok" && state !== "rejected") {
      waiting ||= `${f.dataset.maui} never answered`;
    }
  }
  el.setAttribute("data-maui-selftest", found.length ? "fail" : waiting ? "waiting" : "pass");
  el.setAttribute("data-maui-answered", String(answered));
  el.textContent = found.length ? found.join("\n") : waiting || (screen ? "the presenter showed its first screen" : "the page loaded");
}

document.addEventListener("maui:screen", write);
document.addEventListener("maui:done", () => {
  answered += 1;
  write();
});
document.addEventListener("DOMContentLoaded", write);
window.addEventListener("load", write);
