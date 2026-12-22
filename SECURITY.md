# Security policy

## Supported versions

Pravel is in development and has no stable release. Only the latest state of the `main` branch gets security fixes.

## Report a vulnerability

Please do not open a public issue. Use [private vulnerability reporting](https://github.com/praveldev/pravel/security/advisories/new) on GitHub, which only the maintainers can read. Include:

- what an attacker can do, and what they need for it
- the smallest program or request that shows it
- the commit, the features you use and the version of Rust

We confirm the report, tell you whether we can reproduce it, and agree with you on when to publish it. You are named in the advisory unless you prefer not to be.

## What counts

Examples: a request that passes a guard it should not pass, one client that gets the answer of another, a request that stops the server or uses memory without a limit, and a secret that appears in an error, a log or `Debug` output.

The key in `crates/platform-axum/tests/fixtures` is a self-signed test certificate for `localhost`. It protects nothing and is public on purpose.
