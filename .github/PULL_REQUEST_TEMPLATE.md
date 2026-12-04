<!-- Outside pull requests aren't accepted until a contributor agreement is in place. See CONTRIBUTING.md. -->

**What this changes**

**Spec**
- [ ] Matches SPEC.md, or the difference is written up in docs/PROPOSALS.md

**Checks**
- [ ] `cargo test`
- [ ] `cargo clippy --all-targets -- -D warnings`
- [ ] `cargo fmt --check`
- [ ] `cargo run -p cli -- check examples`
- [ ] Every new compiler error has a test for its message and fix line
