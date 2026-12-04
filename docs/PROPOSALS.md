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
