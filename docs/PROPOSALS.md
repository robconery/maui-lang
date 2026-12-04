# Proposed spec changes

On December 4, 2026 Rob gave his OK, and SPEC.md draft 2 absorbed the proposals that are built: the keywords and type forms, `because`, the sample's signature and body, no parentheses, routing, number format, the name `maui`, replay for asynchronous storage, the calibration line, `maui dev`, pages, the page check, deploy through Cloudflare's API, the storage lookup rule, the SQL check, the deploy check on stored fields, the concurrency rule, Postgres through Hyperdrive, and `Session`.

These are still open, one reason each.

- **Add type invariants (`always`).** See question 2 in QUESTIONS.md. Not built, and the agent test showed agents reach for it.
- **Add `maui fmt`.** The spec says a built-in formatter enforces one way to write each thing, but no command runs it.
- **Show `!` in the `maui read` margin** for a line with a warning, so the page is honest about what the compiler noticed.
- **Call `maui new` projects "hello" by default,** so the first command a newcomer types always works.
- **Serve pages from Workers Static Assets.** Asset requests are free and don't count toward the 100,000 requests a day. Pages still ship inside the Worker script.
- **Presenter keywords,** so the presenter, not the HTML, chooses the operation a form calls, and presenter examples can test the calls.
- **Joining text.** `+` works only on numbers, so a presenter can't say "Added eggs." The first real app needed it.

From the Stripe webhook example (examples/webhook.mz, gaps listed in docs/WHY.md):

- **A signed-request check for webhooks.** Stripe, GitHub and most other senders sign the raw body with HMAC-SHA256; without a way to verify that, a webhook receiver accepts forged events.
- **Secrets.** A webhook signing key has to live somewhere the source and the agent can't read, such as a Worker secret named in the module header.
- **Internal operations.** Every operation is a public endpoint, so a command meant only for other modules, such as `Order.record`, can be called directly.
- **Exempting one operation from sign-in.** With Cloudflare Access on, outside services such as Stripe can't reach any operation.
- **`Int or none`.** Outside services send numbers that may be null, and today that is a 400.
- **Examples that fix another module's port.** An example can't start from an empty table that belongs to a module it uses.
