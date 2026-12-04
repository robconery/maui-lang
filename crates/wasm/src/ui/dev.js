// dev.js: `maui dev` only. Runs the Worker's own host.js and the compiled app.wasm in this
// browser tab, with D1 stood in by localStorage, so a preview needs no Node, no Wrangler
// and no account. The browser compiles the WebAssembly to machine code, as V8 does on Cloudflare.

const PREFIX = "maui-dev:" + location.port + ":";

// The three statements host.js sends to D1, kept in localStorage.
function table(sql) {
  const m = sql.match(/"([^"]+)"/);
  return m ? m[1] : "";
}

function statement(sql, args = []) {
  return {
    bind: (...a) => statement(sql, a),
    async first() {
      if (!sql.startsWith("SELECT")) return null;
      const v = localStorage.getItem(PREFIX + table(sql) + ":" + args[0]);
      return v === null ? null : { value: v };
    },
    async all() {
      const pre = PREFIX + table(sql) + ":";
      const keys = Object.keys(localStorage).filter((k) => k.startsWith(pre)).sort().slice(0, args[0]);
      return { results: keys.map((k) => ({ value: localStorage.getItem(k) })) };
    },
    async run() {
      if (sql.startsWith("INSERT")) localStorage.setItem(PREFIX + table(sql) + ":" + args[0], args[1]);
      return { success: true };
    },
  };
}

const DB = {
  prepare: (sql) => statement(sql),
  async batch(stmts) {
    const out = [];
    for (const s of stmts) out.push(await s.run());
    return out;
  },
};

function rows() {
  return Object.keys(localStorage).filter((k) => k.startsWith(PREFIX));
}

window.__mauiTransport = (async () => {
  const [{ createHost }, wasmModule, schema] = await Promise.all([
    import("/_maui/host.js"),
    WebAssembly.compileStreaming(fetch("/_maui/app.wasm")),
    fetch("/_maui/schema.json").then((r) => r.json()),
  ]);
  const host = createHost(wasmModule, schema);
  return async (request) => {
    const res = await host.fetch(request, { DB });
    queueMicrotask(badge);
    return res;
  };
})();

function badge() {
  let el = document.querySelector(".maui-dev");
  if (!el) {
    el = document.createElement("div");
    el.className = "maui-dev";
    el.setAttribute("data-maui-dev", "");
    el.innerHTML = '<span></span><button type="button">Clear data</button>';
    el.querySelector("button").addEventListener("click", () => {
      for (const k of rows()) localStorage.removeItem(k);
      badge();
    });
    document.body.append(el);
  }
  const n = rows().length;
  el.querySelector("span").textContent = `maui dev · ${n} stored row${n === 1 ? "" : "s"} in this browser`;
}

if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", badge);
else badge();
