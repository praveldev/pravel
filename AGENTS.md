# Instructions for AI assistants

**You write an application that uses pravel:** read [skills/pravel/SKILL.md](skills/pravel/SKILL.md). It has the commands, a complete feature with its test, the compiler messages and their fixes, and the list of extensions. To make it available in your own project, copy the folder `skills/pravel` to `.claude/skills/pravel`, or to the place where your tool looks for skills.

**You change this repository:** read [CONTRIBUTING.md](CONTRIBUTING.md) first. In short:

- `crates/` holds the framework, `examples/` a separate workspace of sample applications.
- A change is done when these pass: `cargo fmt --all --check`, `cargo clippy --workspace --all-targets --all-features -- -D warnings`, `cargo test --workspace`.
- No `unwrap`, `expect`, `panic!`, `todo!`, indexing or `unsafe` outside tests. The lints refuse them.
- Everything is in English, and every function has a `///` comment that says what it does and when it fails.
- A mistake in the wiring of an application must be a compile error, and a macro only writes what a user could write by hand.
- When you change what users write, change the skill and the README too: their Rust blocks run as tests.
