# Agent first-try test

The spec's acceptance test: an agent given only the reference and example modules writes a correct new module on the first try. This file tracks the results by model.

## How a run works

1. Copy `docs/REFERENCE.md` and the example files into an empty folder.
2. Give a fresh agent only that folder and the task below. It may not run `maui`, `cargo` or anything else, and it writes each file once.
3. Run `maui check` on what it wrote. A first-try pass is `ok` with no errors, including the page opening in headless Chrome.

## UI run 1: Tip jar (December 4, 2026)

Context: REFERENCE.md and the teller demo (`account.mz`, `money.mz`, `teller.mz`, `pages/index.html`).

Task: a `jar.mz` model module (a Jar with an id and a total, stored through a port; open a jar, look one up, add a tip that must be over 0 and at most 10,000, each rule with a `because`; examples including a rejected one), a `screen.mz` presenter, and a `pages/index.html` that opens or looks up a jar, shows its total, takes a tip, and shows the reason when a tip is refused.

| Model | First try | What went wrong |
| --- | --- | --- |
| Sonnet | ✓ pass | Nothing. 2 modules, 7 operations; the page opened in Chrome and showed its first screen. |
| Opus | ✗ 2 errors | Used `jar` in an example as if it stood for some Jar (`given Jars.find id == jar`). An example can only name the operation's parameters, cases and literals. |
| Haiku | ✗ 3 errors | Used `Money` without copying `money.mz` into the project. |

First-try rate: 1 of 3.

What changed in the compiler because of it:

- A field whose type doesn't exist is now one error. Before, every use of the field was another error: Haiku's one mistake showed as 6 errors, now 3, all pointing at the real cause.
- An example name that isn't a parameter now gets a fix that lists the parameters and says an example can't make up a value.
- The fix line for a bad `given` is written for the operation's own parameter, not a fixed `account.balance` example.

Open questions the agents raised, for the reference:

- What value a command sends to `data-maui-then` (the saved owned value, or the command's answer).
- Whether a command form must send every field of a stored record or only its id.
- How to check a query that returns `T or none` in an example (`then result == none` works).
- That the presenter's `start` runs by itself when the page opens (Haiku wasn't sure).

## Module run 1: data access and sign-in (December 4, 2026)

Context: REFERENCE.md and the six example modules (`bookmark.mz` added to show `Session`, lookups by field, list lookups and `delete`). The PROMPTS.md step 2 briefs for Invoice and Signup were dropped because the examples already contain those modules; a library-loans brief replaced them.

Tasks: Inventory (reserve and release stock, never below zero), Loans (lend a book once, return it, list a member's loans), and Notes (each note owned by the signed-in person, who alone can archive or delete it; list your own).

| Brief | Model | First try | What went wrong |
| --- | --- | --- | --- |
| Inventory | Sonnet | ✗ 1 error | `ensures stock.on_hand >= 0` on release failed for a generated stock that was already negative. The language has no way to say a stored value is never negative (QUESTIONS, step 1, item 2). |
| Loans | Sonnet | ✗ 2 errors | `given is_free loan == true`: a `given` can't fix what a module query returns. |
| Notes | Sonnet | ✗ | An apostrophe in an example name (`someone else's note`), then `note` as a parameter name: `note` was the comment keyword. Passes once both are fixed. |
| Notes | Opus | ✗ | The same two mistakes. Passes once both are fixed. |
| Notes | Haiku | ✗ | The same two, plus field columns not aligned, `Session` used without `port Session`, and an owner check that reads the stored row, which examples didn't fix with `given Store.find ...`. Haiku's tools couldn't list `examples/`, so it read only `account.mz`. |

First-try rate: 0 of 5. With the compiler changes below, Notes passes on Sonnet and Opus as written.

What changed because of it:

- **`note` is no longer reserved as a name.** A line starting with `note` is a comment unless `note` is followed by `with` or an operator, where it names a value. All three models modelled a Note type and named its parameter `note`.
- **An apostrophe outside quotes** now says to leave it out of names, instead of listing the operators.
- **A keyword used as a parameter name** says so and suggests `item is Note`.
- **A `given` on a module query** says a given can't fix a query and to fix the values it reads.
- **`Session` or `Clock` used without a declaration** now gets the exact header lines in its fix, and the reference says built-in ports are declared like any other.

Still open, for Rob:

- **Type invariants (`always`).** Inventory's failure is the gap QUESTIONS.md has listed since step 1. "Stock never goes below zero" can't be stated on the type, so an `ensures` about it fails on generated rows that break it.
- **Formatting is an error.** Haiku's file failed first on column alignment. A `maui fmt` command (PROPOSALS.md) would let an agent fix that in one step.
