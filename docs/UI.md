# User interfaces in Maui

A proposal, with a working prototype. December 4, 2026.

Rob's ask: Maui apps should have real user interfaces in plain HTML and JavaScript, with no npm or Node anywhere, built by agents and checked for correctness. The UI should follow one clear pattern. Rob picked model view presenter with a passive view.

## The recommendation

**Model view presenter, with a passive view and a pure presenter.**

| Part | What it is | Where it lives | How it is checked |
| --- | --- | --- | --- |
| Model | The app's modules and operations, unchanged | `account.mz` | Examples, contracts, generated inputs, as today |
| Presenter | A module of pure queries that owns the screen's state | `teller.mz` | Its own examples, in Wasmtime, on every `maui check` |
| View | Plain HTML that shows the screen and names events | `pages/index.html` | `maui check` reads it against the operations, exactly |

The view holds no logic. It shows fields of the screen and says which operation a form calls and which presenter query hears the answer. Every decision is in a `.mz` file, so everything an agent can get wrong is something the compiler checks.

The delegate pattern was the other option Rob floated. It's close to what `maui.js` does inside (a form fires `maui:done` when the answer arrives), but as the structure people write, callbacks on objects are harder to check and easier for agents to get wrong. Pure queries over a screen value fit a language whose values never change.

## What a page looks like

The presenter is an ordinary module. Its owned type is the screen. `start` builds the first screen, and every other query takes what happened plus the screen and returns the next screen:

```
module Teller
  owns Teller
    account  Account or none
    message  Text
    tone     quiet | good | bad
  uses Account

query start
  returns Teller
  does
    Teller with account: none, message: "Open an account, or look one up by its id.", tone: quiet

query refused reason is Text, on: teller
  returns Teller
  ensures result.message == reason
  example
    refused "there is not enough money", on: teller
    then result.tone == bad
  does
    teller with message: reason, tone: bad
```

The view names the presenter, shows the screen, and connects forms:

```html
<body data-maui-presenter="teller">
  <p data-maui-text="message" data-maui-mark="tone"></p>
  <section data-maui-show="account">
    <span data-maui-text="account.balance"></span> cents
    <form data-maui="account/withdraw" data-maui-then="teller/saved" data-maui-else="teller/refused">
      <input type="hidden" name="account.id" data-maui-value="account.id">
      <input name="amount" type="number">
      <button>Withdraw</button>
    </form>
  </section>
</body>
```

When the form is sent, `Account.withdraw` runs in the Worker. If a `requires` line says no, its `because` reason goes to `teller/refused`, which puts it on the screen. The page then shows the new screen. That's the whole loop.

| Attribute | Meaning |
| --- | --- |
| `data-maui-presenter="teller"` | The page's presenter. `Teller.start` gives the first screen. |
| `data-maui="account/withdraw"` | The form calls this operation. Input names are parameter names, with dots for record fields. |
| `data-maui-then`, `data-maui-else` | The presenter query that gets the answer, or the `because` reason. |
| `data-maui-event="teller/start"` | A button that runs a presenter query with just the screen. |
| `data-maui-text`, `data-maui-value` | Show a screen field as text, or put it in an input. |
| `data-maui-show="account"` | Shown while the field is set. `tone:bad` matches a case. `!account` turns it around. |
| `data-maui-mark="tone"` | Copies a field to `data-tone="bad"`, so CSS can style it. |

## What the prototype does

All of it is in this change, and none of it needs Node, npm or a Cloudflare account to try.

- **A generated page for every app.** Each module gets a section and each operation a form, typed from its parameters: numbers for `Int` and `Money`, a select for `open | frozen`, a fieldset for a record. Every `because` reason is listed under its form as "Says no when ...", and appears inline when the Worker says no. It is the app's admin screen for free, at `/` until the project writes its own page and at `/_maui/` after that.
- **`maui.js`**, about 250 lines with no dependencies, connects forms and runs presenters. Presenter queries run in the browser tab, in the same compiled WebAssembly the Worker runs, so a screen change never waits on the network.
- **`maui check` reads the pages.** A page that names an operation, an input, a presenter query or a screen field that doesn't exist is an error that points at the HTML line and ends with a fix. A `then` query that takes the wrong type of answer is an error too.
- **`maui dev`** serves the app at `http://127.0.0.1:8787` from the `maui` binary. Operations run in the browser tab through the same `host.js` and `app.wasm` the Worker uses, with D1 stood in by the browser's localStorage. The tab reloads when a `.mz` file or a page changes. If the check fails, the tab shows the errors instead.
- **The Worker serves the pages.** `maui deploy` now bundles them with the Worker. `GET /` is the page, and `POST /module/operation` works exactly as before. The operation list moved to `GET /_maui/operations`.

Try it:

```
cargo build
./target/debug/maui dev demo/teller
```

Then open http://127.0.0.1:8787. `maui dev examples/` shows the generated page for the five example modules.

## Correctness checks without Node

Rob asked for browser checks, something like Playwright hooks. Playwright is a Node package, so it can't be part of the toolchain. Here is how the checks split up without it:

1. **Presenter examples run in Wasmtime.** Every screen change is a query with examples, checked on every `maui check` without a browser. This is where UI behaviour gets tested.
2. **The view is checked exactly.** Because the view is passive, checking that every name it uses exists and has the right type covers what can go wrong in it. These checks earn ✓, since they're exact.
3. **The browser wiring is `maui.js`, and it's the same for every app.** It needs browser tests once, in this repository, not in each app.
4. **Hooks for any browser driver.** Every element a test needs has a stable attribute: `data-maui` on forms, `data-maui-param` on inputs, `data-maui-reason` and `data-maui-result` for answers, and `data-maui-state` on each form, which goes idle, sending, ok, rejected or error. The page's current screen is JSON in `data-maui-screen`, and forms fire `maui:done`. An agent can drive the page with Claude's own browser, a Playwright MCP server it already has, or anything else, without reading the layout.

5. **`maui check` opens the page in a real browser.** Built, December 4. When a project has a `pages/` folder, the check serves the page from the `maui` binary, as `maui dev` does, and opens it in the Chrome, Chromium or Edge already on the machine with `--headless --dump-dom`. A small script loaded first records script errors, whether the presenter's `start` showed a screen, and whether every `data-maui-auto` form got an answer. A failure is an error that points at the page (at the form, when one failed) and fails the check. With no browser installed the check prints a note and goes on. It needs no Node and no new crate. It doesn't click anything: replaying presenter examples through the page is the next step, and driving Chrome over its DevTools protocol would need a WebSocket crate.

## Deploying without Node

Built, December 4: `maui deploy` no longer runs Wrangler. The binary calls Cloudflare's API itself: find the account, create the D1 database, upload the Worker's modules in one multipart request, and turn on its workers.dev address. Two ways to make the HTTPS calls:

- **Run `curl`**, which ships with macOS, most Linux systems and Windows 10 and later. No new crate. The token goes to curl on standard input, never on the command line.
- **Add an HTTP client crate** such as `ureq` with `rustls`. One binary with no outside tools, at the cost of a dependency.

It uses `curl`. The tests stand in for curl and Cloudflare, so the first real deploy is still the first time it meets the live API.

The same change should move pages to Workers Static Assets. Requests for static assets are free and unlimited, and they don't count toward the free plan's 100,000 requests a day ([Cloudflare](https://developers.cloudflare.com/workers/static-assets/billing-and-limitations/)), so only operation calls would use up the budget. The prototype puts the pages inside the Worker script instead, so it works with today's deploy.

## Gaps this turned up

- **Storage can only find one row by its key.** There's no way to list rows, so no app can show "all my invoices". This is the biggest gap for real apps. One fix: a port query `all` that returns `List of T up to N`, which keeps loops bounded.
- **No sign-in.** Anyone with the URL can call any command. Already open in QUESTIONS.md.
- **Page loads count as Worker requests in the prototype.** A first visit fetches about seven files, each one a Worker request, and the budget report doesn't count them. Moving pages to Static Assets fixes this, since asset requests are free.
- **Presenter queries are counted in the budget** as Worker requests, and `Teller.saved` even shows a read, though they run in the browser. The budget should leave out modules that only pages call.
- **`maui dev` isn't Cloudflare.** It runs the same `host.js` and WebAssembly, but in the browser, with localStorage for D1. It's for seeing the app, not for measuring it.
- **A record that isn't stored yet comes from the client.** That's how `create` works, and it means a client could create an account with any balance if `create` didn't require zero. This was already the design; pages make it easier to hit.

## Spec changes to approve

These are in PROPOSALS.md. SPEC.md is unchanged.

- Add `maui dev` to the commands table.
- Add a short Pages section: the `pages/` folder, the `data-maui` attributes, and a presenter as a module with a `start` query.
- Add a row to "What the compiler checks": a page that names an operation, input, presenter query or screen field that doesn't exist is an error, in v0.
- Say that `maui deploy` talks to Cloudflare's API directly, with no Wrangler and no Node.
- Later: presenter keywords, so the presenter rather than the HTML picks which operation a form calls. That's the full Elm shape, and it would let presenter examples test the calls too.
