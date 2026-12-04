// dev.js: `maui dev` only. Runs the Worker's own host.js and the compiled app.wasm in this
// browser tab, with D1 stood in by localStorage, so a preview needs no Node, no Wrangler
// and no account. The browser compiles the WebAssembly to machine code, as V8 does on Cloudflare.

const PREFIX = "maui-dev:" + location.port + ":";

// The store host.js uses, kept in localStorage: one entry per row, holding the row and its
// version. It answers the same lookups, guards and unique fields as the D1 store, with no SQL.
function storeFor(schema) {
  const at = (table, key) => PREFIX + table + ":" + JSON.stringify(key);
  const tableRows = (table) =>
    Object.keys(localStorage)
      .filter((k) => k.startsWith(PREFIX + table + ":"))
      .map((k) => JSON.parse(localStorage.getItem(k)))
      // Rows saved by maui 0.2 hold the row alone.
      .map((v) => (v && "row" in v && "version" in v ? v : { row: v, version: 1 }))
      .sort((a, b) => {
        const key = schema.tables[table].key;
        return a.row[key] < b.row[key] ? -1 : a.row[key] > b.row[key] ? 1 : 0;
      });
  return {
    async ensure() {},
    async find(table, field, value) {
      return tableRows(table).find((r) => r.row[field] === value) || null;
    },
    async filter(table, field, value, max) {
      return tableRows(table).filter((r) => r.row[field] === value).slice(0, max);
    },
    async all(table, max) {
      return tableRows(table).slice(0, max);
    },
    async commit(writes, seen) {
      for (const s of seen) {
        const now = tableRows(s.table).find((r) => r.row[s.found ? schema.tables[s.table].key : s.field] === (s.found ? s.key : s.value));
        if (s.found ? !now || now.version !== s.version : now) throw new Error("NOT NULL constraint failed: _maui_guard.ok");
      }
      const next = new Map();
      for (const w of writes) {
        const t = schema.tables[w.table];
        const k = at(w.table, w.row[t.key]);
        if (w.store === "delete") {
          next.set(k, null);
          continue;
        }
        const old = next.has(k) ? next.get(k) : JSON.parse(localStorage.getItem(k));
        for (const f of t.unique) {
          const clash = tableRows(w.table).find((r) => r.row[f] === w.row[f] && r.row[t.key] !== w.row[t.key]);
          if (clash) throw new Error(`UNIQUE constraint failed: ${w.table}.${f}`);
        }
        next.set(k, { row: w.row, version: old ? old.version + 1 : 1 });
      }
      for (const [k, v] of next) {
        if (v === null) localStorage.removeItem(k);
        else localStorage.setItem(k, JSON.stringify(v));
      }
    },
  };
}

function rows() {
  return Object.keys(localStorage).filter((k) => k.startsWith(PREFIX));
}

window.__mauiTransport = (async () => {
  const [{ createHost }, wasmModule, schema] = await Promise.all([
    import("/_maui/host.js"),
    WebAssembly.compileStreaming(fetch("/_maui/app.wasm")),
    fetch("/_maui/schema.json").then((r) => r.json()),
  ]);
  // In the preview everyone is signed in as dev@localhost, so Session.email has a value.
  const host = createHost(wasmModule, schema, {}, { store: storeFor(schema), email: "dev@localhost" });
  return async (request) => {
    const res = await host.fetch(request, {});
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
  el.querySelector("span").textContent = `maui dev · signed in as dev@localhost · ${n} stored row${n === 1 ? "" : "s"} in this browser`;
}

if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", badge);
else badge();
