# Build order

One prompt per Claude Code session. Start a fresh session (or run `/clear`) before each one. Each prompt assumes CLAUDE.md and SPEC.md are in the project root.

## 1. Reference and examples (done December 3, 2026)

Already run. The results are in docs/REFERENCE.md, docs/QUESTIONS.md, docs/PROPOSALS.md and examples/. Start at step 2 once QUESTIONS.md has been reviewed. The prompt is kept for the record.

```
Read SPEC.md. Do not write any Rust in this session.

1. Write docs/REFERENCE.md: the whole language on one page. Grammar, every keyword, the rules for
   indentation, calls, bounded loops and recursion, and the three margin marks. Pick a source file
   extension and state it.
2. Write five example modules in examples/. Start with the Account module from the spec. Together
   the five must use every keyword in the spec's keyword table except actor, show one module
   depending on another through uses, and include one example that ends in "then rejected".
3. Write docs/QUESTIONS.md: every place the spec was ambiguous or silent, the option you chose,
   and why, in one line each.

Stop there and report. I will review REFERENCE.md and QUESTIONS.md before the next step.
```

## 2. Agent test (not run yet)

```
Test whether an agent can learn the language from the page.

For each of these three briefs, start a fresh subagent that is given only docs/REFERENCE.md and
the files in examples/, and ask it to write the module:
- Invoice: add a line item, total the invoice, mark it paid. Paid invoices reject new line items.
- Inventory: reserve stock for an order, release a reservation. Stock never goes below zero.
- Signup: register an email once, confirm it with a token. A second signup with the same email
  is rejected.

Review each result against REFERENCE.md line by line. Record in docs/AGENT_TEST.md: pass or fail
on the first try, and every mistake with the part of the reference that failed to prevent it.
Then revise REFERENCE.md to fix those gaps and run the three briefs again with fresh subagents.
Report both rounds.
```

## 3. Parser and formatter (done December 4, 2026)

```
Create the Cargo workspace from the layout in CLAUDE.md. Build crates/syntax: lexer, parser and
formatter for everything in docs/REFERENCE.md. Build crates/cli with `maui check` (parse only for
now) and `maui read`.

Every syntax error points at the source line and ends with a one-line fix. Add a test per error.
All files in examples/ must parse, and formatting them must change nothing.
Show me the plan first.
```

## 4. Architecture checks (done December 4, 2026)

```
Build the v0 architecture checks from the "What the compiler checks" table in SPEC.md: undeclared
dependency, dependency cycle, fan-out cap, a query that writes, IO outside a declared port, and
the two cohesion warnings. Wire them into `maui check`.

For each check, add one passing and one failing fixture under tests/, with the exact error text
asserted. Show me the plan first.
```

## 5. WebAssembly output and examples (done December 4, 2026)

```
Build crates/wasm: compile the language to WebAssembly as described in "From source to machine
code" in SPEC.md. One arena per request, ports as imports. Run every example block as compiled
WebAssembly in Wasmtime from `maui check`, cached per operation.

No interpreter anywhere, including for tests. Show me the plan first, including the memory layout
for strings and records.
```

## 6. Contracts and margin marks (done December 4, 2026)

```
Check requires and ensures on the examples and on generated inputs. Show the margin marks in
`maui read` and `maui check` exactly as SPEC.md defines them: contracts show ~ in v0, never ✓.
A contract broken by a generated input is an error that prints the input. Show me the plan first.
```

## 7. Free plan budget report (done December 4, 2026)

```
Create targets/cloudflare-free.limits from the limits table in SPEC.md. Count the worst-case reads
and writes of every command. Add the budget report to `maui check` as shown in SPEC.md: per-request
limits are errors, daily limits are capacity warnings, expects turns a warning into pass or fail,
CPU is measured with Wasmtime instruction counting and labelled "measured". Every line that is
not a pass ends with a one-line fix. Show me the plan first.
```

## 8. Deploy (built December 4, 2026; not deployed yet)

```
Build `maui deploy` for the Cloudflare Workers free plan: generate the JavaScript entry file that
loads the WebAssembly and binds ports to D1 and Durable Object SQLite, then deploy. `maui deploy`
refuses when the budget report has an error, and prints the live URL and the budget summary when
it succeeds. Build `maui new` so a new project deploys as-is.

Stop and ask me when you need a Cloudflare API token. Read it from the OS keychain, never from a
file. Show me the plan first.
```

## 9. Teach and ship (teach done December 4, 2026; ship not built)

```
Build `maui teach`, which writes docs/REFERENCE.md into the agent instructions file of the current
project. Build `maui ship "message"` on an embedded Jujutsu library with Git storage, recording which
contracts and dependencies changed. Show me the plan first.
```
