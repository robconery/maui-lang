# Maui: a language for agents, read by people

Spec, draft 2. December 4, 2026. Draft 1 was December 3. Named December 4: the language is Maui, after Rob's French bulldog, the command line tool is `maui`, and source files end in `.mz`. Draft 2 folds in docs/PROPOSALS.md, data access and sign-in, with Rob's OK.

## Summary

Build a small compiled language that AI agents write and people read. One file shows the architecture, the contract, the tests and the verification status, top to bottom. The compiler rejects code that breaks the declared architecture or the contract, compiles what passes straight to WebAssembly, and deploys it to Cloudflare's free plan with one command.

The pitch: teach your agents this language, deploy your idea for free, and read the code to confirm it does what it says.

The business goal is a language good enough that Cloudflare wants to own it. That goal sets two constraints on everything below: it runs on Cloudflare only, and it costs nothing to build and deploy.

## Goals

- **Readable above all.** Reading the file is the human review step, so the file has to carry everything a reviewer needs.
- **Guarantees come from the compiler.** Review for architecture and contract adherence happens at compile time, on every change.
- **Coupling and cohesion are enforced.** This is the rule set that matters most. SOLID follows from it.
- **Compiled, never interpreted.** Source becomes WebAssembly, and the runtime compiles WebAssembly to machine code.
- **Free.** The toolchain is open source and the deploy target is Cloudflare's free plan.
- **Learnable by an agent from one page.** Agents have no training data for a new language, so the reference and the compiler errors have to do the teaching.
- **Fast feedback.** Checks that don't need a build finish in milliseconds.

### Out of scope for now

- Other clouds. AWS and the rest stay out until Cloudflare is done well.
- Turing-complete domain code. The core is total on purpose (see Language rules).
- A package ecosystem.
- Proofs in v0. Contracts are tested in v0 and proved in v1.

## What a file looks like

This is one module as the tool will display it in v1. The marks in the left margin are drawn by the tool. Nobody types them.

```
  module Account
    owns Account
    uses Money
    port Ledger

  query can_withdraw amount is Money, from: account
    returns Bool
    does
      amount <= account.balance

  command withdraw amount is Money, from: account
    writes Ledger
✓   requires amount > 0 because "there is nothing to withdraw"
✓   requires can_withdraw amount, from: account because "there is not enough money"
~   ensures  account.balance == before.balance - amount

✓   example
      given account.balance == 100
      withdraw 30, from: account
      then  account.balance == 70

✓   example overdraft
      given account.balance == 100
      withdraw 500, from: account
      then  rejected because "there is not enough money"

    does
      Ledger.save account with balance: account.balance - amount
```

Reading order:

- **Architecture** is the first four lines. The module owns one type, may depend on Money, and may reach the outside world only through the Ledger port. Anything in a body that isn't listed there is a compile error.
- **Contract** is the `requires` and `ensures` lines. A `because` gives the reason a caller sees when the call is rejected.
- **Tests** are the `example` blocks. They are real expressions in the language, so there is no separate test file and no glue code.
- **Verification** is the left margin.
- **Body** comes last, under `does`.

### Margin marks

| Mark | Meaning |
| --- | --- |
| ✓ | Proved, or an exact check passed (an architecture rule, an example). |
| ~ | Tested on the examples and on generated inputs. Not proved. |
| ✗ | Failed. The build stops. |

In v0 every `requires` and `ensures` line shows ~, because v0 has no prover. The mark changes to ✓ in v1 when the proof goes through. A proof that times out stays at ~, so the page never claims more than the compiler knows.

## Language rules

### Shape

- Every line is a keyword followed by an expression. Indentation shows nesting. There are no braces, no parentheses and no annotations.
- There is one way to write each thing, and a built-in formatter enforces it.
- Keywords read like English, and the grammar is strict. Free-form English is easy to read and ambiguous to write.
- Values are immutable.
- A parameter named after a type has that type: `account` is an `Account`. Any other parameter states its type once: `amount is Money`.
- Calls use keyword arguments after the first: `withdraw 30, from: account`.
- Numbers have no separators in code: `expects 2000 a day`.

### Keywords

| Keyword | Where | Meaning |
| --- | --- | --- |
| `module` | Top of file | Names the module. |
| `owns` | Module header | The one type this module is responsible for. Every command and query must take or return it. |
| `uses` | Module header | Other modules this one may depend on. Anything unlisted is a compile error. |
| `port` | Module header | An outside capability such as storage, a queue or HTTP. The only way to do IO. |
| `query` | Operation | Reads only. A query that writes is a compile error. |
| `command` | Operation | May change state through a port. |
| `reads`, `writes` | Operation | The ports this operation touches, and how. |
| `requires` | Contract | Must be true before the call. |
| `ensures` | Contract | Must be true after the call. `before` refers to the state at entry. |
| `because` | Contract | The reason given when a `requires` rejects a call. `then rejected because "..."` insists on that rule. |
| `example` | Test | `given`, a call, `then`. Runs on every check. |
| `does` | Body | The implementation. |
| `expects` | Operation, optional | Declared load, such as 2,000 calls a day. Lets the compiler turn a limit warning into pass or fail. |
| `actor` | v1 | A unit with private state and one thread. Compiles to a Durable Object. |
| `returns`, `is`, `as` | Operation, parameter, type | The result type; a parameter's type; a type that wraps a built-in (`owns Money as Int`). |
| `let`, `when`, `otherwise` | Body | Names a value; chooses between branches. |
| `with` | Expression | A copy with fields changed: `account with balance: 0`. |
| `note` | Anywhere | A comment line. |

Type forms: `a | b` is a choice of named cases, `T or none` may be missing, and `List of T up to N` is a list with a fixed maximum. List expressions are `count of`, `sum of ... for each ... in`, `every ... in ... has` and `plus`.

### Totality

Domain code is total: every function terminates. Loops have a stated bound, and recursion has to shrink its input. Server loops, retries and IO live in the adapters behind ports.

Two things follow from this. Contracts become much easier to check automatically. And the compiler can count the worst-case reads and writes of every command, which is what makes the limit report possible.

## What the compiler checks

| Check | Result | Version |
| --- | --- | --- |
| A dependency that isn't listed in `uses` | Error | v0 |
| A dependency cycle between modules | Error | v0 |
| More dependencies than the fan-out cap | Error | v0 |
| A query that writes | Error | v0 |
| IO outside a declared port | Error | v0 |
| A page that names an operation, input, presenter query or screen field that doesn't exist | Error | v0 |
| Generated SQL with anything but fixed text and bound values | Error | v0 |
| A deploy that changes the stored kind of a field, or a table's key | Error | v0 |
| An operation that doesn't take or return the owned type | Warning | v0 |
| A module whose operations split into two groups that share no types | Warning | v0 |
| A failing example | Error | v0 |
| A contract broken by a generated input | Error | v0 |
| A Cloudflare per-request limit exceeded | Error | v0 |
| A Cloudflare daily limit that caps usage | Warning | v0 |
| A contract proved for all inputs | ✓ mark | v1 |
| Compiled output that doesn't match the source | Error | v1 |

Coupling rules are errors because they can be decided exactly. Cohesion can be scored but not proved, so those checks are warnings. The fan-out cap is a fixed number in the language: five. It is not a setting.

The tool also records how many modules each change touches. A change that edits six modules is evidence that the boundaries are wrong.

## From source to machine code

1. The parser and the architecture checks run in the tool's own front end. No build is needed, so this step takes milliseconds.
2. Examples and generated tests run as compiled WebAssembly in Wasmtime. Results are cached per operation and re-run only when that operation's text changes.
3. The compiler emits WebAssembly directly.
4. On Cloudflare, V8 compiles the WebAssembly to machine code when the Worker loads. No interpreter runs the program at any stage.

- The compiler is written in Rust and ships as one binary.
- Memory is one arena per request, freed when the request ends. Immutable values and a total core make this safe without a garbage collector or a borrow checker.
- Ports compile to WebAssembly imports. A module can call only what it imports, so the runtime blocks undeclared IO even if the compiler has a bug.
- WebAssembly calls are synchronous and D1 is not. The host runs a call, and when it needs a row it hasn't fetched, it fetches the row and runs the call again. Writes are held until the call ends and then committed in one D1 batch, which is one transaction.
- Workers need a JavaScript entry file to load the WebAssembly and connect ports to Cloudflare bindings. The tool generates it. No application logic lives there.

### What is trusted

The claim the tool makes: if the page shows ✓, the shipped WebAssembly does what the contract says, assuming the WebAssembly runtime and the hardware are correct. The trusted parts are the compiler (until v1 checks each build's output against its source), the generated entry file, V8 and the processor.

## Cloudflare free plan

The deploy target is the Workers free plan. These are the limits the compiler works from, as published by Cloudflare in December 2026.

| Resource | Free plan limit |
| --- | --- |
| Requests | 100,000 a day |
| CPU time | 10 ms per request. Time spent waiting on storage isn't counted. |
| Subrequests | 50 per request |
| Memory | 128 MB |
| Worker size | 64 MiB |
| D1 | 5 GB total, 500 MB per database, 10 databases. 5 million rows read and 100,000 rows written a day. 50 queries per request. |
| KV | 100,000 reads and 1,000 writes a day |
| Durable Objects | SQLite-backed only |
| R2 | 10 GB |

Two Cloudflare products are left out because they aren't free: Containers need the $5 plan, and Artifacts lists its free tier as coming soon.

### Limit report at compile time

Every `maui check` ends with a budget report.

```
Account                 ✓ checked
  withdraw  2 writes, 1 read
            0.4 ms CPU (measured)

Free plan budget
✓ CPU      0.4 of 10 ms per call
✓ Queries  3 of 50 per request
! Writes   withdraw caps at 50,000 calls a day
! KV       audit.log is on KV: 1,000 writes a day
           fix: move to D1
✗ Report   monthly_report can run 120 queries, limit is 50
           fix: page it
```

- Per-request limits are errors. They are knowable at compile time, and `maui deploy` refuses to ship.
- Daily limits are warnings shown as capacity: how many calls a day fit under the cap.
- An `expects` line turns a capacity warning into pass or fail.
- CPU is measured by running the examples with instruction counting. The report says measured.
- Every line that isn't a pass carries a one-line fix, written for the agent as much as for the person.
- The limits live in a data file per target, so the numbers can be updated without a new compiler. Cloudflare changed two of them in September 2026. The file also holds `wasm_instructions_per_ms`, which turns counted instructions into milliseconds.
- The default storage port is D1 or Durable Object SQLite. KV's 1,000 writes a day is too low for a default.
- D1 fails queries once a daily limit is passed and stays that way until midnight UTC. That is why the report runs on every check.

## Data access

- **A storage port keeps one type in a D1 table,** one column per field. Its queries are named freely, and their shape says what they do. One parameter named after a field, returning `T or none`, finds the row with that value. One such parameter returning `List of T up to N` finds the rows with it. No parameter, returning a list, gives the first N rows. `command save value` and `command delete value` write.
- **Keys and unique fields.** Rows are keyed by the field `query find` looks up, else `id`. Any other `T or none` lookup makes its field unique, and a save that repeats a value there is rejected.
- **Changing fields.** New fields get new columns on the Worker's first request. `maui deploy` refuses a change to a stored field's kind or to a table's key.
- **Only the compiler writes SQL.** Every statement is fixed text with `?` for each value. `maui check` verifies this and shows `✓ SQL  N statements, every value bound`. Source code can't reach SQL, so injection isn't possible.
- **Concurrent writes.** Every row has a version. A command whose rows, or whose listed tables, changed after it read them writes nothing and answers 409. The page sends it again, up to twice.
- **Postgres later.** The host talks to a store layer with find, filter, all and commit. Postgres, with relational and document storage, can come later through Cloudflare's Hyperdrive, behind the same layer, so Cloudflare stays the only target.

## Who is signed in

`port Session` with `query email` returning `Text` is built in, like `port Clock` with `query now`. The email comes only from a Cloudflare Access token whose signature, audience and expiry the host has checked. With no sign-in on the Worker it is `""`, so a rule like `requires Session.email == account.owner` refuses everyone until sign-in is on. `maui dev` signs everyone in as `dev@localhost`.

## Pages

- HTML, CSS and JavaScript in `pages/` are served with the app. Without `pages/index.html`, the app serves a generated page with a form for each operation.
- Pages follow model view presenter with a passive view. The model is the app's modules. The presenter is a module whose owned type is the screen: a `start` query builds the first screen, and every other query takes what happened plus the screen and returns the next one. The view is plain HTML that names operations and presenter queries with `data-maui` attributes and holds no logic.
- Every operation answers at `/module/operation`.
- No Node and no npm. The tool ships the small script that connects pages to operations.

## Commands

| Command | What it does |
| --- | --- |
| `maui new` | Creates a project that already deploys: one module, passing examples and a live URL. |
| `maui check` | Parses, runs every check, and prints the margin marks and the budget report. |
| `maui dev` | Serves the app locally with no account and no Node. Operations run in the browser tab, and data stays there. |
| `maui read` | Shows a module with its margin marks. |
| `maui ship "message"` | Records the change. The compiler states what changed in terms of contracts and dependencies. |
| `maui deploy` | Compiles and deploys to Workers through Cloudflare's API, then prints the live URL and the budget summary. It needs no Wrangler and no Node. |
| `maui teach` | Writes the language reference into the agent's instructions file. |

### Keys

- Keys are set up once at install and stored in the operating system keychain as scoped tokens. They are never written to a file an agent can read.
- Deploy is an effect. A task has to declare it, and a production deploy needs the owner's sign-off on the contract diff.

### Version control without GitHub

- History is kept by an embedded copy of Jujutsu (jj), which stores in Git format. Any Git tool can still read it.
- Review and CI are done by the compiler, so no hosting service is required.
- History is backed up to R2, inside the free 10 GB.
- A commit records meaning as well as lines: which contract changed and which dependency was added.

## Teaching agents

- The whole language reference fits on one page. That is a design limit on the language.
- `maui teach` installs the reference where the agent reads its instructions.
- Compiler errors point at source lines and state the fix in one line. Agents learn this language from errors, since they have no training data for it.
- Acceptance test: an agent given only the reference and five example modules writes a correct sixth module on the first try. The first-try success rate is tracked per model and published.

## What would make Cloudflare want it

Two of Cloudflare's 2026 acquisitions were open source developer tools: [Astro in January](https://www.cloudflare.com/press/press-releases/2026/cloudflare-acquires-astro-to-accelerate-the-future-of-high-performance-web-development/) and [VoidZero, the company behind Vite, in June](https://www.businesswire.com/news/home/20260604108073/en/Cloudflare-Acquires-VoidZero-to-Build-the-Future-of-the-AI-Native-Web). Both are widely used. In the VoidZero announcement Cloudflare tied the deal to AI coding agents and to a one-step path from local code to its network, and it pointed to 13.9 million weekly downloads of its own Vite plugin as evidence that developers had already chosen the combination.

Elegance won't be enough. The bar those deals set is adoption that ends in deploys to Workers. The design choices that serve it:

- **Cloudflare only.** Every feature maps to a Cloudflare product: Workers, D1, Durable Objects, R2, and Artifacts once it has a free tier.
- **Built for agents.** This is the audience Cloudflare said it was buying for.
- **The budget report is an upgrade path.** The line that says a command caps at 50,000 calls a day is also the moment the paid plan makes sense, and the tool can state what the paid plan would allow.
- **Open source with clean ownership.** One copyright holder, and a contributor agreement in place before the first outside commit. Get a lawyer's read on the license before launch.
- **Public numbers.** Deployed apps, deploys per week and the agent first-try success rate.

## Milestones

1. **Reference and agent test.** One page of grammar plus five example modules, then the acceptance test above. About a day. If agents can't write the language from the page, change the syntax before building anything.
2. **v0 compiler.** Parser, architecture checks, examples, generated tests, WebAssembly output, `maui deploy`, the budget report and `maui teach`.
3. **First real app.** Rebuild one small app that already runs in production and deploy it on the free plan.
4. **v1.** Proofs, actors on Durable Objects, and checking each build's output against its source.

## Open questions

- Which prover v1 uses.
- The license.
- Whether history should move from R2 to Artifacts once Artifacts has a free tier.

## Prior work

- [Armin Ronacher, A Language for Agents](https://lucumr.pocoo.org/2026/2/9/a-language-for-agents/) (February 2026). Argues that today's languages gave things up for brevity because typing was laborious.
- [Zero, from Vercel Labs](https://infoq.com/news/2026/08/vercel-ships-zero-ai). An experimental systems language that treats the agent as the main reader of compiler output.
- [Winglang](https://www.cbinsights.com/company/winglang). A cloud language that put application and infrastructure code in one model across providers. Its company ceased operation in April 2025. This spec supports one cloud for that reason.
- [Trustworthy Software Project Generation](https://arxiv.org/html/2605.26017v1) (arXiv, May 2026). An agent proved the pure modules of a project in a theorem prover and left IO in ordinary code.
- [Popcorn 1.0](https://elixirforum.com/t/popcorn-v1-0-is-out-and-runs-on-the-beam/77188). The BEAM running in WebAssembly. Not used here because it puts an interpreter and an unproven VM between the code and the processor.
- [Jujutsu (jj)](https://github.com/jj-vcs/jj). The version control system embedded by `maui ship`.

## Sources for the limits

- [Workers limits](https://developers.cloudflare.com/workers/platform/limits/)
- [Workers pricing](https://developers.cloudflare.com/workers/platform/pricing/)
- [D1 limits](https://developers.cloudflare.com/d1/platform/limits/)
- [D1 free tier enforcement, September 2026](https://developers.cloudflare.com/changelog/post/2026-09-01-d1-free-tier-limit-enforcement/)
- [KV limits](https://developers.cloudflare.com/kv/platform/limits/)
- [Durable Objects pricing](https://developers.cloudflare.com/durable-objects/platform/pricing/)
- [Storage options, including R2](https://developers.cloudflare.com/workers/reference/storage/overview/)
- [Containers pricing](https://developers.cloudflare.com/containers/pricing/)
- [Artifacts](https://www.cloudflare.com/products/artifacts/)
