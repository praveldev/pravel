//! Misuse: every file in `tests/ui` must fail to compile with exactly the errors in its `.stderr` file. With the feature
//! `global`, rustc says less about a missing provider, and the files in `tests/ui_global` are compared instead.

use std::path::PathBuf;
use std::process::Command;

/// Compiler that wrote the `.stderr` files, in any patch release. Messages differ between minor versions.
const PINNED: &str = "rustc 1.100.";

/// Environment variable that turns a skipped misuse suite into a failure (set it in CI).
const REQUIRE: &str = "PRAVEL_REQUIRE_UI";

/// Runs `rustc` with the given arguments and returns its trimmed standard output.
fn rustc_output(args: &[&str]) -> String {
    let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
    let output = Command::new(rustc).args(args).output();
    let stdout = output.map(|o| o.stdout).unwrap_or_default();
    String::from_utf8_lossy(&stdout).trim().to_string()
}

/// Tells whether the `rust-src` component is installed, since two expected outputs quote the standard library.
fn has_rust_src() -> bool {
    let sysroot = PathBuf::from(rustc_output(&["--print", "sysroot"]));
    sysroot.join("lib/rustlib/src/rust/library").is_dir()
}

/// Compares the errors, or skips the comparison under another compiler.
///
/// With `PRAVEL_REQUIRE_UI` set, a skip fails instead. After a deliberate change of a message, run it with
/// `TRYBUILD=overwrite` and read the difference.
#[test]
fn misuse() {
    let required = std::env::var_os(REQUIRE).is_some();
    let version = rustc_output(&["--version"]);
    if !version.starts_with(PINNED) {
        let message = format!("the misuse suite needs {PINNED}x, this is {version}");
        assert!(
            !required,
            "{REQUIRE} is set and the suite would be skipped: {message}"
        );
        println!("SKIPPED: {message} (set {REQUIRE} to make a skip an error)");
        return;
    }
    if !has_rust_src() {
        let hint = "the component rust-src is missing and two expected outputs quote the standard library; \
                    run `rustup component add rust-src`";
        assert!(
            !required,
            "{REQUIRE} is set and the suite cannot match: {hint}"
        );
        println!("HINT: {hint}");
    }
    trybuild::TestCases::new().compile_fail(if cfg!(feature = "global") {
        "tests/ui_global/*.rs"
    } else {
        "tests/ui/*.rs"
    });
}
