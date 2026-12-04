# Maui: a language for agents, read by people

The language is Maui, named after Rob's French bulldog. The command line tool is `maui`, and source files end in `.mz`.

The spec is the source of truth. Read it before any work:

@SPEC.md

If the code and the spec disagree, stop and say so. Do not edit SPEC.md. Put proposed spec changes in `docs/PROPOSALS.md` with a one-line reason each.

## What this is

A small compiled language that AI agents write and people read. One file shows the architecture, the contract, the tests and the verification status. The compiler rejects code that breaks the declared architecture or the contract, compiles to WebAssembly, and deploys to Cloudflare's free plan.

## Rules with no exceptions

- No interpreters. Source compiles to WebAssembly. Examples and generated tests run as compiled WebAssembly in Wasmtime.
- Cloudflare only. No other deploy target.
- Free only. Nothing may need a paid Cloudflare plan.
- The compiler is Rust, one Cargo workspace, one binary.
- The surface syntax has no braces and no annotations. Every line is a keyword followed by an expression.
- No settings or flags unless the spec names them.
- Every compiler error points at the user's source line and ends with a one-line fix.
- Platform limits come from `targets/cloudflare-free.limits`. Never hardcode a limit.
- The ✓ mark is for proofs and exact checks only. In v0, `requires` and `ensures` lines show ~.
- The language reference in `docs/REFERENCE.md` stays on one page. If a feature won't fit, flag it.

## Layout

- `crates/syntax`: lexer, parser, formatter
- `crates/check`: architecture, cohesion, contract and limit checks
- `crates/wasm`: WebAssembly output
- `crates/cli`: the `maui` binary
- `docs/`: REFERENCE.md, QUESTIONS.md, PROPOSALS.md, AGENT_TEST.md
- `examples/`: example modules, each one must pass `maui check`
- `targets/`: one limits file per deploy target
- `tools/`: `lint_examples.py`, a stopgap shape check for examples until the parser exists
- `PROMPTS.md`: the build order, one step per session

## Commands

- Build: `cargo build`
- Test: `cargo test`
- Lint: `cargo clippy --all-targets -- -D warnings`
- Format check: `cargo fmt --check`
- Check the examples: `cargo run -p cli -- check examples/`
- Until the parser exists: `python3 tools/lint_examples.py examples/*.mz`

## Done means

- `cargo test`, clippy and the format check all pass.
- Every file in `examples/` passes `maui check`.
- New behavior has a test. Every compiler error has a test that asserts its message and its fix line.
- A subagent has reviewed the diff against SPEC.md and reported gaps that affect correctness.

## How to work

- One step from PROMPTS.md per session. Stop at the end of the step and report what was built, what was skipped and what is still open.
- Show a plan before writing code.
- Ask before adding a dependency. Fewer crates is better.
- When the spec leaves something open, pick the simplest option, write it in `docs/QUESTIONS.md` with the reason, and keep going.
- Commit locally after each passing step. The repo is public at github.com/robconery/maui-lang; push only when Rob asks.
