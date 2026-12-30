//! `pravel check` with the real Cargo, on a project without dependencies (rules CK1 to CK4).

// Clippy allows `unwrap` in test functions only, not in the helpers they share.
#![allow(clippy::unwrap_used, clippy::indexing_slicing)]

use std::{fs, path::PathBuf, process::Command};

use serde_json::{Value, json};

/// A folder with a library. It is removed when the test ends.
struct Sandbox(PathBuf);

impl Sandbox {
    /// Creates the library with this source.
    fn new(test: &str, source: &str) -> Self {
        let root = std::env::temp_dir().join(format!("pravel-check-{test}-{}", std::process::id()));
        fs::remove_dir_all(&root).ok();
        fs::create_dir_all(root.join("src")).unwrap();
        let manifest = "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        fs::write(root.join("Cargo.toml"), manifest).unwrap();
        fs::write(root.join("src/lib.rs"), source).unwrap();
        Self(root)
    }

    /// Runs `pravel check` and returns the exit code and standard output.
    fn check(&self, args: &[&str]) -> (i32, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_pravel"))
            .arg("check")
            .args(args)
            .current_dir(&self.0)
            .env("CARGO", env!("CARGO"))
            .env("CARGO_TARGET_DIR", self.0.join("target"))
            .env("CARGO_NET_OFFLINE", "true")
            .output()
            .unwrap();
        let code = output.status.code().unwrap();
        (code, String::from_utf8(output.stdout).unwrap())
    }

    /// Runs `pravel check --json` and returns the exit code and the result, which must be one line.
    fn json(&self) -> (i32, Value) {
        let (code, stdout) = self.check(&["--json"]);
        assert_eq!(stdout.lines().count(), 1, "{stdout}");
        (code, serde_json::from_str(&stdout).unwrap())
    }
}

impl Drop for Sandbox {
    /// Removes the folder.
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

/// CK1: a project without a problem passes every step.
#[test]
fn ck1_everything_passes() {
    let source = "//! A library.\n\n/// Tests nothing.\n#[cfg(test)]\n#[test]\nfn passes() {}\n";
    let sandbox = Sandbox::new("passes", source);
    let (code, result) = sandbox.json();
    assert_eq!(code, 0, "{result}");
    assert_eq!(
        result,
        json!({
            "ok": true, "format": "passed", "lint": "passed", "test": "passed",
            "tests": {"passed": 1, "failed": 0, "ignored": 0}, "problems": [],
        })
    );
}

/// CK1, CK3, CK4: format, a lint and a failed test are all in one result, each with what is needed to fix it.
#[test]
fn ck1_all_steps_report_in_one_run() {
    let source = "//! A library.\n\nfn unused() {}\n\n#[cfg(test)]\n#[test]\nfn fails() {\n  assert_eq!(1 + 1, 3);\n}\n";
    let sandbox = Sandbox::new("fails", source);
    let (code, result) = sandbox.json();
    assert_eq!(code, 1, "{result}");
    for step in ["format", "lint", "test"] {
        assert_eq!(result[step], "failed", "{result}");
    }
    let problems = result["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 3, "{result}");
    assert_eq!(
        problems[0]["message"],
        "`src/lib.rs` is not formatted. Run `pravel format`"
    );
    assert_eq!(problems[1]["code"], "dead_code");
    assert_eq!(
        (&problems[1]["file"], &problems[1]["line"]),
        (&json!("src/lib.rs"), &json!(3))
    );
    assert_eq!(problems[2]["test"], "fails");
    assert_eq!(problems[2]["line"], 8);
    let (code, text) = sandbox.check(&[]);
    assert_eq!(code, 1);
    assert!(
        text.contains("error[dead_code]: function `unused` is never used\n  --> src/lib.rs:3:4\n"),
        "{text}"
    );
    assert!(
        text.ends_with("test    failed (0 passed, 1 failed, 0 ignored)\n"),
        "{text}"
    );
}

/// CK3: the tests are skipped when the code does not compile, and the unused import is not told until it does.
#[test]
fn ck3_code_that_does_not_compile() {
    let source = "//! A library.\n\n/// Returns a name.\npub fn name() -> String {\n    \"cat\"\n}\n\nuse std::fs;\n";
    let sandbox = Sandbox::new("broken", source);
    let (code, result) = sandbox.json();
    assert_eq!(code, 1);
    assert_eq!(result["test"], "skipped", "{result}");
    let problems = result["problems"].as_array().unwrap();
    assert_eq!(problems.len(), 1, "{result}");
    assert_eq!(problems[0]["code"], "E0308");
    let details = problems[0]["details"].to_string();
    assert!(details.contains("write `.to_string()`"), "{details}");
}

/// CK2: a folder without a project gives a result too.
#[test]
fn ck2_no_project() {
    let sandbox = Sandbox::new("none", "");
    fs::remove_file(sandbox.0.join("Cargo.toml")).unwrap();
    let (code, result) = sandbox.json();
    assert_eq!(code, 1);
    assert_eq!(result["ok"], false);
    assert_eq!(result["problems"][0]["step"], "project");
}
