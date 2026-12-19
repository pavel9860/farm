## What and why

<!-- What does this change, and why? Link the issue if there is one. -->

## Checklist

- [ ] `cargo fmt --all`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace`
- [ ] Tests cover the new behavior (written from the behavior, not the code)
- [ ] `CHANGELOG.md` updated for user-visible changes
- [ ] New shortcuts have an action name, a default chord and a help row
- [ ] No `unwrap`/`expect` outside tests; no blocking work on the UI thread
