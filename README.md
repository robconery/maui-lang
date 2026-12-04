<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="docs/assets/maui-logo-dark.png">
    <img src="docs/assets/maui-logo.png" width="420" alt="maui: a happy French bulldog's face next to the word maui, with a wave underneath">
  </picture>
</p>

# Maui

Maui is a small compiled language that AI agents write and people read. One file holds the architecture, the contract, the tests and what's been verified, top to bottom. The compiler rejects anything that breaks the declared architecture or the contract, compiles what passes straight to WebAssembly, and ships it to Cloudflare Workers on the free plan.

It's named after my little brown French bulldog, Maui, and I wanted the compiler to be the same kind of buddy: happy to see you, right there next to you while you work, and always ready to help. It reads every line along with you (and your agent), points at the exact spot when something's off, and tells you how to fix it in one line. When everything checks out, `maui check` ends with `Maui does a happy wiggle.` Frenchies don't have much tail to wag, so the whole back end gets involved. I love that so much.

<p align="center">
  <img src="docs/assets/maui-surf.png" width="440" alt="Maui the French bulldog grinning in a Hawaiian shirt and a teal bandana, sitting between a surfboard, a wave and a terminal prompt">
</p>

> **Status: v0, experimental.** The compiler builds, checks and runs everything below, and deploys it to Cloudflare. Nothing here is stable yet, and the syntax will change if agents struggle to write it.

**Try it live:** [teller.redfour.workers.dev](https://teller.redfour.workers.dev) is [`demo/teller`](demo/teller), deployed with `maui deploy` on the free plan. It's a public toy with made-up accounts, so anyone can open one.

## Why

[docs/WHY.md](docs/WHY.md) explains how Maui works and what makes it different, in plain terms.

Agents write a lot of code now, and I end up reading it. Most languages make that hard, because the things a reviewer actually cares about (what this module is allowed to touch, what it promises, whether those promises were checked) are scattered across config, test folders and somebody's head. Maui puts all of it on the page, and the compiler holds the code to it on every change.

So the deal is: teach your agent Maui, deploy your idea for free, and read the code to confirm it does what it says.

## What a module looks like

This is `maui read examples/account.mz`. The marks in the left margin come from the compiler. Nobody types them.

```
  module Account
    owns Account
      id       Id
      balance  Money
      status   open | frozen
    uses Money
    port Ledger
      query find id
        returns Account or none
      command save account

  command withdraw amount is Money, from: account
    writes Ledger
    expects 2000 a day
~   requires can_withdraw amount, from: account because "there is not enough money"
~   ensures  account.balance == before.balance - amount
~   ensures  account.balance >= 0
✓   example
      given account.balance == 100
      withdraw 30, from: account
      then account.balance == 70
✓   example overdraft
      given account.balance == 100
      withdraw 500, from: account
      then rejected because "there is not enough money"
    does
      Ledger.save account with balance: account.balance - amount
```

Read it top to bottom:

- **Architecture** is the header. `Account` owns one type, may depend on `Money`, and reaches the outside world only through the `Ledger` port. Anything in a body that isn't declared there is a compile error.
- **Contract** is the `requires` and `ensures` lines. A `because` on a `requires` line is what a caller hears when the call is turned away, and an example can insist on it: `then rejected because "there is not enough money"` only passes when that rule is the one that said no.
- **Tests** are the `example` blocks. They're ordinary Maui, so there's no test file and no glue.
- **Verification** is the margin. ✓ means an exact check passed. ~ means tested on the examples and on generated inputs, but not proved. ✗ means it failed and the build stopped.
- **The body** comes last, under `does`.

There are no braces, no parentheses and no annotations. Every line is a keyword followed by an expression, and the formatter enforces one way to write each thing. The whole language fits on [one page](docs/REFERENCE.md), on purpose, because that page is all an agent gets.

## What the compiler checks

| Check | Result |
| --- | --- |
| A dependency that isn't listed in `uses` | Error |
| A dependency cycle between modules | Error |
| More than five dependencies | Error |
| A query that writes, directly or through something it calls | Error |
| IO outside a declared port | Error |
| A failing example | Error |
| A contract broken by a generated input | Error |
| A Cloudflare per-request limit exceeded | Error |
| An operation that doesn't take or return the owned type | Warning |
| A module whose operations split into groups that share no types | Warning |
| A Cloudflare daily limit that caps usage | Warning, or pass/fail with `expects` |

Every error points at your source line and ends with a one-line fix, written for the agent as much as for you. When the mistake looks like a typo, the fix names the word you probably meant:

```
error: query grow writes Store; a query never writes
  --> tests/arch/query_writes/fail/aa.mz:12:10
   |
12 |   writes Store
   |          ^
   = fix: make it a command, or change `writes` to `reads`
```

```
error: Account has no field `balanse`
  --> examples/account.mz:42:20
   |
42 |   requires account.balanse > 0
   |                    ^
   = fix: change `balanse` to `balance`; its fields are id, balance, status
```

## The budget report

Every `maui check` ends with what your code costs on Cloudflare's free plan. CPU is measured by running the compiled WebAssembly with instruction counting. Reads and writes are counted from the code, worst case.

```
Free plan budget
✓ CPU       0.056 of 10 ms per call (measured)
✓ Queries   5 of 50 per request
✓ Memory    64 KiB of 128 MB per request (measured)
✓ Size      20 KiB of 64 MiB Worker
! Writes    6 operations cap at 100,000 calls a day
            Account.deposit, Invoice.add, Invoice.send, Invoice.pay,
            Signup.register, Signup.confirm
            fix: declare `expects N a day` on each to turn this into pass or fail
✓ Writes    Account.withdraw expects 2,000 of 100,000 calls a day

ok: 5 modules, 15 operations, 0 warnings, 11 budget warnings. Maui is happy, with a few notes above.
```

The limits live in [`targets/cloudflare-free.limits`](targets/cloudflare-free.limits), so when Cloudflare changes a number you edit a file, not the compiler.

## Getting started

On macOS or Linux:

```bash
curl -fsSL https://raw.githubusercontent.com/robconery/maui-lang/main/install.sh | sh
```

That downloads one prebuilt binary for your machine from [GitHub Releases](https://github.com/robconery/maui-lang/releases), checks its SHA-256, and puts it in `~/.local/bin`. On Windows, download `maui-x86_64-pc-windows-msvc.zip` from the same page and put `maui.exe` on your PATH. Then:

```bash
maui new hello
cd hello
maui dev
```

That's Maui saying hi: a small web app with a page, a presenter and passing examples, open in your browser at http://127.0.0.1:8787. `maui check` shows the margin marks and the free plan budget, and `maui deploy` puts it on Cloudflare. Pages are plain HTML; see [docs/UI.md](docs/UI.md). `maui check` and `maui dev` need nothing else installed. `maui deploy` talks to Cloudflare's API with the `curl` your system already has. No Node, no npm.

### Building from source

You need Rust (stable).

```bash
git clone https://github.com/robconery/maui-lang.git
cd maui-lang
cargo install --path crates/cli
```

The first build takes a few minutes, mostly Wasmtime. Releases are built by [`.github/workflows/release.yml`](.github/workflows/release.yml) whenever a `v*` tag is pushed.

| Command | What it does |
| --- | --- |
| `maui new <name>` | Creates a web app: a module, a presenter, a page and passing examples. |
| `maui dev [path]` | Serves the app at http://127.0.0.1:8787 and reloads it when a file changes. |
| `maui check [path]` | Parses, runs every check, runs the examples and generated inputs in Wasmtime, opens the page in headless Chrome if one is installed, and prints the budget. |
| `maui read <file.mz>` | Shows a module with its margin marks. |
| `maui deploy [path]` | Builds the Worker and deploys it to Cloudflare Workers with a D1 database. |
| `maui teach [path]` | Writes the language reference into your agent's `CLAUDE.md` or `AGENTS.md`. |
| `maui ship "message"` | Not built yet. |

### Deploying

`maui deploy` refuses to ship anything with a failing check. It reads your Cloudflare API token from the macOS keychain and never writes it to a file:

```bash
security add-generic-password -s maui -a cloudflare -w
```

Paste a token with Workers and D1 edit rights. Every query and command is exposed at `POST /module/operation`, JSON in and JSON out, and `GET /_maui/operations` lists them. `GET /` serves the app's page (see docs/UI.md). A call that breaks a `requires` gets a 422 with the reason, such as `{"rejected": true, "reason": "there is not enough money"}`.

Anyone with the URL can call those endpoints until you turn on Cloudflare Access, which is free for up to 50 people. In the dashboard, open the Worker, then Settings, then Domains & Routes, and turn on Cloudflare Access for its workers.dev address. Then set the two values it shows as the Worker's `POLICY_AUD` and `TEAM_DOMAIN` variables, and the Worker checks every request's Access token itself: signature, audience and expiry. `maui deploy` prints these steps.

### Editor support

`editors/vscode` is a VS Code extension with syntax highlighting for `.mz` files and two matching color themes, Maui Dark and Maui Light. To use it from a clone, link it into your extensions folder and reload VS Code:

```bash
ln -s "$PWD/editors/vscode" ~/.vscode/extensions/robconery.maui-0.1.0
```

## How it works

- The compiler is Rust, one Cargo workspace, one binary. It writes WebAssembly bytes directly, with no LLVM and no interpreter anywhere.
- Examples and generated tests run as compiled WebAssembly in [Wasmtime](https://wasmtime.dev), with fuel metering for the CPU numbers. Results are cached per operation.
- Ports compile to WebAssembly imports, so a module can only call what it declared, even if the compiler has a bug.
- On Cloudflare, a generated JavaScript entry file connects the ports to D1. It holds no application logic. Storage reads replay deterministically, and a command's writes commit together in one batch.
- Domain code is total: every loop has a bound and nothing recurses. That's what lets the compiler count the worst-case reads and writes of every command.

The repo layout:

```
crates/syntax   lexer, parser, formatter
crates/check    architecture, cohesion, contract and budget checks
crates/wasm     WebAssembly output, the Wasmtime runner, the Worker bundle
crates/cli      the maui binary
docs/           the one-page reference, open questions, spec proposals
examples/       five example modules, each passes maui check
targets/        one limits file per deploy target
tests/arch/     a passing and a failing project for every architecture rule
```

## Where it's going

The [spec](SPEC.md) has the whole plan. The short version:

1. **v0** (here now, mostly): parser, checks, examples, generated tests, WebAssembly, deploy, the budget report and `teach`.
2. **The agent test:** give a model the one-page reference and five example modules, and see if it writes a correct sixth module on the first try. If it can't, the syntax changes before anything else gets built.
3. **First real app:** rebuild something small that already runs in production.
4. **v1:** proofs (so ~ can become ✓), actors on Durable Objects, and checking each build's output against its source.

The open design decisions are in [docs/QUESTIONS.md](docs/QUESTIONS.md). If you have opinions about any of them, open an issue. I'd love to hear them.

## Contributing

Issues and ideas are very welcome. I'm not taking pull requests from outside yet, because I want a contributor agreement in place first. [CONTRIBUTING.md](CONTRIBUTING.md) has the details.

## License

Maui is dual licensed under either of

- the [MIT License](LICENSE-MIT), or
- the [Apache License, Version 2.0](LICENSE-APACHE)

at your option, the same way Rust and most of its ecosystem are.

Cheers!
