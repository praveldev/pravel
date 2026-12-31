//! The commands that `pravel` prints for adding packages, run as printed with the real Cargo (rules CA1, CA2 and GR5),
//! in a project whose `pravel` has a version. The registry is a folder of empty crates, so no network is used.

// Clippy allows `unwrap` in test functions only, not in the helpers they share.
#![allow(clippy::unwrap_used)]

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// The version of the framework and of its extensions in the registry of the sandbox.
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// A folder with an application, a registry that stands for crates.io and a home of Cargo. It is removed when the test
/// ends.
struct Sandbox(PathBuf);

impl Sandbox {
    /// Creates the registry and an application that depends on `pravel` by its version.
    fn new(test: &str) -> Self {
        let root = std::env::temp_dir().join(format!("pravel-add-{test}-{}", std::process::id()));
        fs::remove_dir_all(&root).ok();
        fs::create_dir_all(&root).unwrap();
        let sandbox = Self(root);
        for (name, version, features) in [
            ("pravel", VERSION, &[][..]),
            (
                "pravel-orm",
                VERSION,
                &["sqlite", "postgres", "mysql", "migrations"],
            ),
            ("pravel-validation", VERSION, &["openapi"]),
            ("pravel-openapi", VERSION, &[]),
            ("pravel-testing", VERSION, &[]),
            ("serde", "1.0.0", &["derive"]),
            ("serde_json", "1.0.0", &[]),
            ("tokio", "1.0.0", &["macros", "rt"]),
            ("schemars", "1.0.0", &["rust_decimal1", "chrono04"]),
            ("uuid", "1.0.0", &["v4"]),
        ] {
            let features: String = features.iter().map(|one| format!("{one} = []\n")).collect();
            sandbox.write(
                &format!("registry/{name}/Cargo.toml"),
                &format!(
                    "[package]\nname = \"{name}\"\nversion = \"{version}\"\nedition = \"2024\"\n\n\
                     [features]\n{features}"
                ),
            );
            sandbox.write(&format!("registry/{name}/src/lib.rs"), "");
            sandbox.write(
                &format!("registry/{name}/.cargo-checksum.json"),
                "{\"files\":{}}",
            );
        }
        sandbox.write(
            "home/config.toml",
            &format!(
                "[source.crates-io]\nreplace-with = \"sandbox\"\n\n[source.sandbox]\ndirectory = '{}'\n",
                sandbox.0.join("registry").display()
            ),
        );
        sandbox.write("shop/src/lib.rs", "");
        sandbox
    }

    /// Writes the manifest of the application with these lines after the dependency on `pravel`.
    fn manifest(&self, rest: &str) {
        self.write(
            "shop/Cargo.toml",
            &format!(
                "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2024\"\n\n[dependencies]\n\
                 pravel = \"{VERSION}\"\n{rest}"
            ),
        );
    }

    /// Writes a file and the folders it is in.
    fn write(&self, file: &str, content: &str) {
        let path = self.0.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    /// Runs `pravel` in the application and returns whether it succeeded, and its standard error.
    fn pravel(&self, args: &[&str]) -> (bool, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_pravel"))
            .args(args)
            .current_dir(self.0.join("shop"))
            .env("CARGO", env!("CARGO"))
            .env("CARGO_HOME", self.0.join("home"))
            .env("CARGO_NET_OFFLINE", "true")
            .output()
            .unwrap();
        (
            output.status.success(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }

    /// Runs every `pravel add` line of `message` as it is printed, each of which must succeed, and returns how many
    /// there were.
    fn run_printed(&self, message: &str) -> usize {
        let lines = message
            .lines()
            .filter_map(|line| line.trim().strip_prefix("pravel "))
            .filter(|line| line.starts_with("add "));
        let mut ran = 0;
        for line in lines {
            let args: Vec<&str> = line.split_whitespace().collect();
            let (succeeded, stderr) = self.pravel(&args);
            assert!(succeeded, "pravel {line}: {stderr}");
            ran += 1;
        }
        ran
    }

    /// Returns the manifest of the application.
    fn read_manifest(&self) -> String {
        fs::read_to_string(Path::new(&self.0).join("shop/Cargo.toml")).unwrap()
    }
}

impl Drop for Sandbox {
    /// Removes the folder of the sandbox.
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

/// The command that generates a resource with a table.
const PRODUCTS: [&str; 4] = ["generate", "resource", "products", "name:string"];

/// GR5: the lines printed for a project without the packages of a resource run as printed, and the resource is then
/// generated.
#[test]
fn gr5_the_printed_lines_add_what_is_missing() {
    let sandbox = Sandbox::new("gr5");
    sandbox.manifest("");
    let (succeeded, message) = sandbox.pravel(&PRODUCTS);
    assert!(!succeeded, "{message}");
    assert_eq!(sandbox.run_printed(&message), 2, "{message}");
    let manifest = sandbox.read_manifest();
    assert!(manifest.contains("\"migrations\""), "{manifest}");
    let (succeeded, message) = sandbox.pravel(&PRODUCTS);
    assert!(succeeded, "{message}");
}

/// GR5: the line with the features for OpenAPI names two packages, one of them of pravel, and runs as printed.
#[test]
fn gr5_the_printed_line_for_openapi() {
    let sandbox = Sandbox::new("openapi");
    sandbox.manifest(&format!(
        "pravel-openapi = \"{VERSION}\"\npravel-orm = {{ version = \"{VERSION}\", features = [\"sqlite\", \
         \"migrations\"] }}\nserde = {{ version = \"1\", features = [\"derive\"] }}\n\n[dev-dependencies]\n\
         pravel-testing = \"{VERSION}\"\nserde_json = \"1\"\ntokio = {{ version = \"1\", features = [\"macros\", \
         \"rt\"] }}\n"
    ));
    // A `decimal` makes `schemars` needed, so the line has two packages.
    let priced = ["generate", "resource", "products", "price:decimal"];
    let (succeeded, message) = sandbox.pravel(&priced);
    assert!(!succeeded, "{message}");
    assert!(message.contains("schemars/rust_decimal1"), "{message}");
    assert_eq!(sandbox.run_printed(&message), 1, "{message}");
    let (succeeded, message) = sandbox.pravel(&priced);
    assert!(succeeded, "{message}");
}

/// CA1: a version that the user writes and a feature named without it reach Cargo in a form it takes.
#[test]
fn ca1_a_version_of_the_user_with_features() {
    let sandbox = Sandbox::new("ca1");
    sandbox.manifest("");
    let (succeeded, message) = sandbox.pravel(&["add", "serde@1", "uuid", "-F", "serde/derive"]);
    assert!(succeeded, "{message}");
    let manifest = sandbox.read_manifest();
    assert!(manifest.contains("\"derive\""), "{manifest}");
}
