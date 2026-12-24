# Contributing to Pravel

Thank you for helping. This page says how to build and test the repository, and what a change needs to be accepted.

## Before you write code

- **A bug**: open an issue with the smallest program that shows it. A pull request with a failing test is even better.
- **A feature**: open an issue first. The core stays small, so much of what an application needs belongs in a crate of its own on top of the public API. If it can be built that way, it is not part of this repository.
- **A vulnerability**: do not open an issue. See [SECURITY.md](SECURITY.md).

## Build and test

You need Rust 1.100 or newer, with `rustfmt` and `clippy`. The tests need no server and no network, except the first download of the dependencies.

```bash
cargo fmt --all --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace
cargo test --workspace --all-features
```

All of them must pass. CI also builds the crates without their default features and checks the documentation.

The messages of the compiler for wrong programs are recorded in `crates/macros/tests/ui`. They change with the version of Rust, so these tests are skipped on every version but the pinned one. When you change a message on purpose, record it again and read the difference:

```bash
TRYBUILD=overwrite PRAVEL_REQUIRE_UI=1 cargo test -p pravel-macros --test ui
```

The tests that compare Pravel with NestJS are a workspace of their own in `tests/parity`, because they use the extensions as well. Run them after a change to routing, the pipeline, the lifecycle or messages:

```bash
(cd tests/parity && cargo test)
```

## Rules for the code

1. **The core works without macros.** A macro only writes builder calls that a user could write by hand.
2. **A wrong structure does not build.** A missing provider, a cycle, or a provider that is not exported is a compile error, not an error at startup.
3. **Requests are handled in the order of NestJS**: middleware, guards, interceptors, pipes, handler, interceptors, and exception filters for errors.
4. **No panics outside tests.** `unwrap`, `expect`, `panic!`, `todo!` and indexing are refused by lints, and `unsafe` is forbidden.
5. **Secrets never reach errors, logs or `Debug`.**
6. **Everything is in English**, and every function has a `///` comment that says what it does and when it fails, not only its name again.

## Crates

| Folder | Crate | Role |
|---|---|---|
| `crates/pravel` | `pravel` | The crate that applications use; it gathers the others |
| `crates/common` | `pravel-common` | Traits, exceptions, `ExecutionContext`, pipes |
| `crates/core` | `pravel-core` | Module graph, execution pipeline, lifecycle |
| `crates/macros` | `pravel-macros` | The attribute macros |
| `crates/platform-axum` | `pravel-platform-axum` | Runs the core on Axum |
| `crates/microservices` | `pravel-microservices` | Message and event patterns, the TCP transport |
| `crates/testing` | `pravel-testing` | Test modules and overrides |
| `crates/cli` | `pravel-cli` | The `pravel` command |

## Pull requests

- One subject for each pull request, with a test that fails without the change.
- Add a line to [CHANGELOG.md](CHANGELOG.md) when users can notice the change, and say so when it breaks code that compiled before.
- Write commit messages as an instruction: "Reject a duplicate route", not "Fixed bug".

## License

Unless you explicitly state otherwise, any contribution intentionally submitted for inclusion in Pravel by you, as defined in the Apache-2.0 license, shall be dual licensed as [MIT](LICENSE-MIT) and [Apache-2.0](LICENSE-APACHE), without any additional terms or conditions.
