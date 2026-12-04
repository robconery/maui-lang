# Contributing to Maui

Thanks for looking! Maui is early, and the most useful thing you can do right now is try it and tell me what breaks or reads badly.

## What I'm taking right now

- **Issues:** bugs, confusing errors, places where the reference and the compiler disagree, and design opinions on anything in [docs/QUESTIONS.md](docs/QUESTIONS.md).
- **Agent reports:** if you hand a model [docs/REFERENCE.md](docs/REFERENCE.md) and the examples and it gets something wrong, that's gold. Open an issue with the prompt, the model and what it wrote.

## Pull requests

Not from outside contributors yet. The plan is to keep one copyright holder and put a contributor license agreement in place before the first outside commit, and that agreement doesn't exist yet. If you open a PR before then I'll have to close it, which I'd hate, so please open an issue instead and we'll sort it out there.

## Working on the code

You need stable Rust. Node.js is only needed to run the Worker locally with Wrangler.

```bash
cargo build
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo run -p cli -- check examples
```

A change is done when all five of those pass. A few rules the project holds to (the long version is in [CLAUDE.md](CLAUDE.md)):

- [SPEC.md](SPEC.md) is the source of truth. If the code and the spec disagree, say so in an issue rather than quietly picking one. Proposed spec changes go in [docs/PROPOSALS.md](docs/PROPOSALS.md).
- No interpreters. Source compiles to WebAssembly, and examples run as compiled WebAssembly in Wasmtime.
- Cloudflare's free plan is the only deploy target, and limits come from `targets/cloudflare-free.limits`, never hardcoded.
- Every compiler error points at a source line, ends with a one-line fix, and has a test that checks both.
- The language reference stays on one page. If a feature won't fit, that's a sign the feature is wrong.
- Ask before adding a dependency. Fewer crates is better.

## Code of conduct

Be kind. The [Code of Conduct](CODE_OF_CONDUCT.md) applies everywhere the project lives.
