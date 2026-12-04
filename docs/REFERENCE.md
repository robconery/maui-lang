# Language reference (v0)

Everything in the language is on this page. Source files end in `.mz`. One module per file, named after the module in lowercase: `account.mz`.

## Shape

- A line is a keyword followed by an expression. The one exception is a field line inside a type: `name Type`.
- Indent two spaces to nest. There are no tabs, braces, parentheses, semicolons or annotations.
- Module and type names are capitalised. Operations, fields and parameters use `snake_case`.
- `note` starts a comment line, unless it stands alone or `with`, `==`, `!=`, `<=`, `>=`, `+`, `*` or `/` follows it: then it names a value, as a parameter `note` of a type Note. Text goes in double quotes. Numbers have no separators: `2000`.

## Module header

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
```

- `owns` names the one type the module is responsible for, with its fields beneath. `owns Money as Int` wraps a built-in type instead.
- `uses` lists the modules this one may name or call. Anything else is a compile error.
- `port` is an outside capability. It lists only the operations this module needs from it. Ports are the only way to do IO. A storage port keeps one type in a table, one column per field. Its queries, named freely, are lookups: one parameter named after a field returns the row with that value as `Type or none`, or the rows with it as `List of Type up to N`; with no parameter, `List of Type up to N` is the first N rows. A lookup parameter takes its field's type. `command save value` and `command delete value` write. Rows are keyed by the field `query find` looks up, else `id`; another `Type or none` lookup makes its field unique, and a save that repeats a value there is rejected.
- Two ports are built in, and declared like any other port. `port Clock` with `query now` returning `Time` is the request time. `port Session` with `query email` returning `Text` is the email of the person signed in through Cloudflare Access, or `""` when the app has no sign-in: `requires Session.email == account.owner because "only the owner may withdraw"`. `maui dev` signs everyone in as `dev@localhost`.
- Built-in types: `Int`, `Text`, `Bool` (`true`, `false`), `Time`, `Id`. `a | b` is a choice of named cases; the same cases in the same order are the same type. `T or none` may be missing, so compare it with `none` before use. `List of T up to N` is a list with a fixed maximum.
- A field whose type is new is defined by the fields indented beneath it.

## Operations

```
query can_withdraw amount is Money, from: account
  returns Bool
  does
    account.status == open and amount > 0 and amount <= account.balance

command withdraw amount is Money, from: account
  writes Ledger
  expects 2000 a day
  requires can_withdraw amount, from: account because "there is not enough money"
  ensures  account.balance == before.balance - amount
  example overdraft
    given account.balance == 100
    withdraw 500, from: account
    then rejected because "there is not enough money"
  does
    Ledger.save account with balance: account.balance - amount
```

- **Parameters.** A parameter named after a type has that type: `account` is an `Account`. Any other parameter states its type once: `amount is Money`. A word before a colon (`from:`) is a label and is written at every call. Over HTTP, the JSON body names each value by its parameter or its label. `with`, `is`, `as`, `and`, `or` and `not` can't be labels.
- **Query.** Has `returns`, may `reads` ports, never `writes`. Its body ends in one expression. `result` names the returned value in `ensures` and `then`.
- **Command.** Has no `returns`, may `reads` and `writes`. It takes exactly one value of the owned type and saves it at most once.
- Every query and command takes or returns the owned type.
- **Line order** inside an operation: `returns`, `reads`, `writes`, `expects`, `requires`, `ensures`, `example`, `does`.
- **Calls.** `withdraw 30, from: account` inside the module. `Account.withdraw 30, from: account` from a module that `uses Account`. `Ledger.save account` for a port. Arguments run to the next comma, comparison, `and`, `or` or end of line. A call is never an argument to another call and never a term in arithmetic: name its result with `let` first.

## Contracts and examples

- `requires` must be true before the call. A call that breaks one is rejected and changes nothing. `because "reason"` at the end of the line is what the caller is told.
- `ensures` must be true after the call. A parameter name means its value after the call. `before` is the owned value at entry.
- Contracts may call queries, port queries included. They never call commands.
- An `example`, with an optional name, is `given` lines, one call, then `then` with a condition or `then rejected`. `then rejected because "reason"` also insists the `requires` with that reason is the one that says no. `given` fixes a value or what a port query returns. Everything else is generated so that every `requires` holds, unless a `given` contradicts one.
- `expects 2000 a day` declares load for the limit report.

## Bodies

- `let name = expression` names a value. Values never change.
- `when condition` yields the indented lines. `otherwise` covers the rest.
- `value with field: expression, field: expression` is a copy with those fields changed, and is one argument: `Ledger.save account with status: frozen, balance: 0`. `Type with field: expression, ...` builds a new value. A bare case name is the case even when an operation shares it.
- Lists: `count of list` (taken before any arithmetic), `list plus item`, `sum of expression for each name in list`, `every name in list has condition`.
- Operators: `+ - * /` on `Int` and on types wrapped `as Int`, with `*` and `/` first and `/` rounding down. `== != < <= > >=`. `and`, `or`, `not`.
- All writes in one command, including those made by the commands it calls, commit together or not at all. If another request changed a row this one read, nothing is written and the app answers 409; pages send it again.

## Totality

- Iteration runs only over lists, and every list type states its maximum, so every loop is bounded.
- An operation may call itself only with a smaller `Int` that stays at zero or above, or with a shorter list.

## Pages

- Every app serves a generated page with a form for each operation. HTML, CSS and JavaScript files in `pages/` are served too; `pages/index.html` replaces the generated page, which moves to `/_maui/`.
- **Model, view, presenter.** The presenter is a module whose owned type is the screen. `query start` returns the first screen; every other query takes the screen and at most one other value and returns the next screen. The view is HTML that only shows the screen and names events.
- `<body data-maui-presenter="teller">` names the presenter. `<form data-maui="account/withdraw">` calls an operation; input names are parameter names, with dots for fields (`account.id`). `data-maui-then="teller/saved"` gets the answer and `data-maui-else="teller/refused"` gets the `because` reason as `Text`. `<button data-maui-event="teller/start">` runs a query on the screen alone.
- `<template data-maui-each="accounts">` repeats its content for each item of a list field; inside, paths read the item, `data-maui-event` hands the item to the query, and a form can call an operation on it (`<input type="hidden" name="line.id" data-maui-value="id">`). An input marked `data-maui-new` gets a fresh id each time its form is sent. `<form data-maui-auto>` is sent when the page opens, after every successful command, and when the screen changes a value its `data-maui-value` inputs show.
- `data-maui-text="account.balance"` shows a screen field, `data-maui-value` fills an input, `data-maui-show="account"` shows while set (`tone:bad` matches a case, `!` turns it around), `data-maui-mark="tone"` sets `data-tone` for CSS.
- `maui check` reads every page: a name it uses that doesn't exist is an error. It also opens `pages/index.html` in headless Chrome, if one is installed: a script error, a presenter that shows no screen or an automatic form with no answer is an error. `maui dev` previews the app in a browser.

## Margin marks

Drawn by the tool, never typed. `✓` proved, or an exact check passed. `~` tested on examples and generated inputs. `✗` failed.
