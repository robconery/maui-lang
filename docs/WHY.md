# How Maui works, and why it's different

## The short version

Maui is a small programming language. AI agents write it, and people read it to check the agents' work. Each file says what the code is allowed to touch, what it promises, and the tests that show it keeps those promises. The compiler refuses to build anything that breaks those rules. What passes becomes WebAssembly and runs on Cloudflare Workers, on the free plan, with one command.

## The problem it addresses

Agents now write a lot of code, and a person still has to decide whether that code is right. In most languages the answers a reviewer needs are spread around: which parts of the system a piece of code may call lives in someone's head or a diagram, the tests live in another folder, and whether anything was checked lives in a CI log. The reviewer has to rebuild all of that before reading a single line.

Maui puts those answers in the file, in a fixed order, and has the compiler check them on every change.

## What a file looks like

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
  requires amount > 0
  requires amount <= account.balance because "there is not enough money"
  ensures  account.balance == before.balance - amount
  example
    given account.balance == 100
    withdraw 30, from: account
    then account.balance == 70
  example overdraft
    given account.balance == 100
    withdraw 500, from: account
    then rejected because "there is not enough money"
  does
    Ledger.save account with balance: account.balance - amount
```

Read it from the top:

1. **The header says what the module may touch.** It owns one type, `Account`. It may use one other module, `Money`. It may reach the outside world only through `Ledger`, which is a table in the database. If the body calls anything not listed here, the file doesn't compile.
2. **`requires` and `ensures` are the promises.** `requires` must be true before the call, or the call is turned away and nothing changes. The text after `because` is the message the caller gets. `ensures` must be true after the call.
3. **`example` blocks are the tests.** Each one sets up values, makes one call, and states the result. They are ordinary Maui, so there is no separate test file.
4. **`does` is the code itself,** and it comes last.

When you run `maui read`, the tool prints a mark next to each promise and test: ✓ when an exact check passed, ~ when it was tested but not proved, and ✗ when it failed. Nobody types the marks.

The syntax is plain on purpose. There are no braces, no brackets and no annotations. Every line starts with a keyword. The whole language fits on [one page](REFERENCE.md), because that page is all an agent gets to learn it from.

## What happens when you run `maui check`

- It parses every file and checks the architecture: undeclared dependencies, dependency cycles, more than five dependencies, a query that writes, or input and output outside a declared port. Each of these is an error.
- It compiles each operation to WebAssembly and runs every example in Wasmtime.
- It generates up to 100 more inputs for each operation and checks every `ensures` against them.
- It writes every SQL statement itself and confirms each one is fixed text with bound values.
- It prints a budget report: CPU per call, database queries per request, memory, Worker size, and how many calls a day fit inside Cloudflare's free limits.
- Every error points at the line in your file and ends with a one-line fix. Agents learn the language from those errors, since they have no training data for it.

## What happens when you run `maui deploy`

The compiler builds one WebAssembly file and a small generated JavaScript file that connects it to Cloudflare. It creates a D1 database (Cloudflare's SQLite), uploads the Worker through Cloudflare's API, and prints the live address. Every operation answers at `POST /module/operation`. HTML pages in `pages/` are served with the app. No Node, no npm and no Wrangler are involved.

## How it's different

- **The architecture is in the file, and the compiler enforces it.** In most languages the rules about what may call what are conventions. In Maui, breaking one stops the build.
- **The tests are in the file, next to the code they test,** and they run on every check along with up to 100 generated inputs per operation.
- **Input and output are locked down twice.** The compiler checks that a module uses only its declared ports, and each port becomes a WebAssembly import, so the running program can't call anything it didn't declare even if the compiler has a bug.
- **SQL injection can't be written.** Source code never contains SQL. The compiler writes every statement and binds every value.
- **Every loop has a limit.** Lists have a stated maximum size and nothing recurses without shrinking. Because of that, the compiler can count the worst-case database reads and writes of every operation.
- **You know what it costs before you deploy.** The budget report says whether an operation fits the free plan, and how many calls a day it can take. An operation that would break a per-request limit doesn't deploy.
- **One program, one target, no bill.** The toolchain is one binary. The only target is Cloudflare, and nothing needs a paid plan.
- **Concurrent writes are handled.** Every stored row has a version. If two requests change the same row at once, the second one saves nothing and answers 409, and the page sends it again.
- **Sign-in is built in.** `Session.email` is the email of the person signed in through Cloudflare Access, so a rule like `requires bookmark.owner == Session.email` is one line.

## What it can't do yet

- Join text, or sort a list.
- Call another web service, or send email.
- Read request headers or the raw request body, keep secrets, or compute a hash or signature.
- Store a number that may be missing (`Int or none`).
- Prove contracts. In v0 every `requires` and `ensures` is tested, not proved, so it shows ~.

## The examples

Every file in [`examples/`](../examples) passes `maui check`. They are checked together as one app.

| File | What it shows |
| --- | --- |
| `money.mz` | A type that wraps a whole number, and a query with a contract |
| `account.mz` | A stored type, deposit and withdraw, rules with reasons |
| `transfer.mz` | One module calling another, where both writes commit together or not at all |
| `invoice.mz` | Lists with a maximum size, sums, and the clock |
| `signup.mz` | A unique field: a second signup with the same email is refused |
| `bookmark.mz` | Rows owned by the signed-in person |
| `rsvp.mz` | Party answers keyed by email, a lookup by answer, and a headcount |
| `order.mz` and `webhook.mz` | A receiver for Stripe's checkout events |

## The Stripe webhook, and what's missing

`webhook.mz` takes the JSON body Stripe sends, unchanged, and records a paid checkout as an `Order`. Maui reads a request body as a JSON object keyed by each parameter's name or label, and Stripe posts `{"id": ..., "type": ..., "data": ...}`, so `receive` takes `id` and then the labels `type:` and `data:`. It records `checkout.session.completed` when the session is paid, and `checkout.session.async_payment_succeeded`, which is how Stripe reports money from a delayed payment method such as a bank debit. Fields Stripe sends that the app doesn't name are ignored. Stripe sends an event again when it doesn't get a 2xx answer, so a repeat of an order already on file is answered 200 and changes nothing. A checkout that isn't paid yet is answered 200 and not recorded.

`crates/wasm/tests/stripe.rs` runs the generated Worker against a trimmed copy of a real event and checks each of those cases.

Do not point a live Stripe account at it. These are the gaps:

1. **The signature isn't checked.** Stripe signs each event with HMAC-SHA256 over the raw body and a timestamp, using a secret only you and Stripe know, and puts the result in the `Stripe-Signature` header. Maui can't read headers or the raw body, can't hold a secret, and has no HMAC. Without this check, anyone who knows the address can post a fake paid checkout.
2. **Every operation is public.** `POST /order/record` can be called directly with a made-up order, and `POST /order/lookup` gives the buyer's email and the amount to anyone who has a checkout session id, which appears in Stripe's success URLs. Maui has no way to mark an operation as callable only from other modules.
3. **Sign-in shuts Stripe out.** With Cloudflare Access turned on, the Worker refuses every request without an Access token, and Stripe doesn't have one. There is no way to exempt one operation.
4. **One event shape per address.** A module owns one type, so `receive` accepts only events whose `data.object` is a checkout session. Any other event gets a 400, and Stripe retries a failed event for up to three days. Subscribe the endpoint to `checkout.session.completed` and `checkout.session.async_payment_succeeded` only. Refunds would need a second module at a second address, so `refunded` is never set. A checkout with nothing to pay (`no_payment_required`) is not recorded.
5. **`amount_total` must be present.** Stripe can send it as `null`, and `Int or none` isn't supported yet. A null amount gets a 400.
6. **No calls out.** The app can't fetch line items from Stripe's API or email a receipt.
7. **The in-file example is weak.** An example can't set what another module's port returns, so the check makes up what `Order.lookup` finds, and `receive`'s example can pass without saving anything. The Node test above is the real check.
8. **Local testing needs a deploy.** Under `maui dev`, operations run in the browser tab, so `stripe listen --forward-to` has nothing to forward to on your machine.
9. **A small one:** when a field is missing, the 400 names the parameter (`payload.object.amount_total`), not the key Stripe sent (`data.object.amount_total`).

The first three are what keep it from being safe to use. The proposals to close them are in [PROPOSALS.md](PROPOSALS.md).
