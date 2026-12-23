# Changelog

Pravel follows [Semantic Versioning](https://semver.org). Before 1.0, a new minor version may break code, and its entry says what to write instead. Every crate of this repository has the same version.

## Unreleased

`pravel-cli` knows applications in a desktop window, with the extension `pravel-app` (not yet on crates.io).

- `pravel add app` adds `pravel-app` and writes the files of a Tauri window. It overwrites no file of yours.
- `pravel build desktop` makes installers with `cargo tauri build`, which needs `cargo install tauri-cli --version "^2" --locked`.
- `pravel start` runs `cargo tauri dev` when `tauri.conf.json` sets `build.devUrl`, and `--watch` also watches the page and the configuration of the window.
- `pravel lint` finds a `#[commands]` block whose class nothing names, as it does for controllers.

## 0.1.0

The first version.

- **Modules and dependency injection**, checked by the compiler: `#[module]`, `#[injectable]`, `use_class`, `use_value`, `use_factory`, `use_existing`, configurable modules and request scope. A missing provider, a cycle, or a provider that is not exported does not compile.
- **The request pipeline of NestJS** on Axum: middleware, guards, interceptors, pipes and exception filters, for the application, a controller or a route.
- **HTTP**: routes, typed parameters, custom decorators, versioning, server-sent events, files, HTTPS with the feature `tls`.
- **Microservices** with the feature `microservices`: message and event patterns, `ClientProxy`, hybrid applications and a TCP transport that talks to NestJS.
- **Lifecycle hooks** and graceful shutdown.
- **`pravel-testing`**: test modules, overrides of providers and guards, requests without a port.
- **`pravel-cli`**: `new`, `generate`, `start --watch`, `build`, `test`, `lint`, `format`, `add` and `remove`.
- **No macros needed**: every macro has a hand-written form on the same public API.
- An agent skill in `skills/pravel` and numbered applications in `examples`.

Sixteen extension crates, each in a repository of its own, are listed in the [README](README.md#extension-crates).
