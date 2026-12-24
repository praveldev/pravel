//! Runs `pravel add app` on new applications, with the real `cargo metadata`. The folders are in the system's temporary
//! folder, outside every workspace. Cargo does not resolve the dependencies: a stand-in answers that, so that nothing
//! needs the network. The checks that build what was written, also by `pravel generate`, are ignored by default.
#![cfg(unix)]
// Clippy allows `unwrap` in test functions only, not in the helpers they share.
#![allow(clippy::unwrap_used)]

use std::{
    fs,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    process::Command,
};

/// A Cargo whose resolution of the whole project always succeeds; everything else is the real one.
const RESOLVES: &str = "#!/bin/sh\n[ \"$*\" = 'metadata --format-version 1' ] && exit 0\nexec \"$REAL_CARGO\" \"$@\"\n";

/// A Cargo that writes a lock file and then cannot resolve the project.
const REFUSES: &str = "#!/bin/sh\nif [ \"$*\" = 'metadata --format-version 1' ]; then\n  echo new > Cargo.lock\n  echo 'error: no matching package named `pravel-app` found' >&2\n  exit 101\nfi\nexec \"$REAL_CARGO\" \"$@\"\n";

/// A folder with a new application `cat-toys` and a stand-in for the folder of `pravel-app`; removed at the end.
struct Sandbox(PathBuf);

impl Sandbox {
    /// Creates the folder and the application.
    fn new(test: &str) -> Self {
        let path = std::env::temp_dir().join(format!("pravel-app-{test}-{}", std::process::id()));
        fs::remove_dir_all(&path).ok();
        fs::create_dir_all(path.join("library")).unwrap();
        fs::write(path.join("library/Cargo.toml"), "").unwrap();
        let sandbox = Self(path);
        sandbox.cargo(RESOLVES);
        let (code, _, stderr) = sandbox.run("", &["new", "cat-toys"]);
        assert_eq!(code, 0, "{stderr}");
        sandbox
    }

    /// Makes `script` the Cargo of the next runs.
    fn cargo(&self, script: &str) {
        let program = self.0.join("cargo");
        fs::write(&program, script).unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    }

    /// Runs `pravel` in `dir` below the folder and returns its exit code and what it printed.
    fn run(&self, dir: &str, args: &[&str]) -> (i32, String, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_pravel"))
            .args(args)
            .current_dir(self.0.join(dir))
            .env("CARGO", self.0.join("cargo"))
            .env("REAL_CARGO", env!("CARGO"))
            .env("CARGO_NET_OFFLINE", "true")
            .output()
            .unwrap();
        (
            output.status.code().unwrap(),
            String::from_utf8(output.stdout).unwrap(),
            String::from_utf8(output.stderr).unwrap(),
        )
    }

    /// Runs `add app` in the application with the stand-in as `pravel-app`, which must succeed.
    fn add(&self) -> String {
        let (code, stdout, stderr) = self.run("cat-toys", &["add", "app", "--path", "../library"]);
        assert_eq!(code, 0, "{stderr}");
        stdout
    }

    /// Fails unless the real Cargo accepts the manifest of the application.
    fn assert_cargo_reads_it(&self) {
        let output = Command::new(env!("CARGO"))
            .args(["metadata", "--format-version", "1", "--no-deps"])
            .current_dir(self.0.join("cat-toys"))
            .output()
            .unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(output.status.success(), "{error}");
    }

    /// Reads a file of the application.
    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.0.join("cat-toys").join(file)).unwrap()
    }

    /// Writes a file of the application.
    fn write(&self, file: &str, content: &str) {
        fs::write(self.0.join("cat-toys").join(file), content).unwrap();
    }

    /// Returns every file of the application with its bytes, in a stable order.
    fn snapshot(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut found = Vec::new();
        collect(&self.0.join("cat-toys"), &mut found);
        found.sort();
        found
    }
}

impl Drop for Sandbox {
    /// Removes the folder.
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

/// Adds every file below `dir` to `found`.
fn collect(dir: &Path, found: &mut Vec<(PathBuf, Vec<u8>)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(&path, found);
        } else {
            found.push((path.clone(), fs::read(&path).unwrap()));
        }
    }
}

/// AP 6.1: the files of a window, the tables of the manifest and the registration of the commands; a second run
/// changes nothing.
#[test]
fn add_app_in_a_new_application() {
    let sandbox = Sandbox::new("new");
    let stdout = sandbox.add();
    for file in [
        "build.rs",
        "tauri.conf.json",
        "capabilities/default.json",
        "icons/icon.png",
        "icons/icon.ico",
        "ui/index.html",
        "ui/app.js",
        "src/app_commands.rs",
    ] {
        assert!(stdout.contains(&format!("created  {file}\n")), "{stdout}");
    }
    assert!(!stdout.contains("not changed"), "{stdout}");
    assert!(stdout.contains("change `identifier`"), "{stdout}");
    assert!(stdout.contains("https://v2.tauri.app/start/prerequisites/"));
    let manifest = sandbox.read("Cargo.toml");
    let library = fs::canonicalize(sandbox.0.join("library")).unwrap();
    for expected in [
        format!(
            "pravel-app = {{ path = '{}', default-features = false }}\n",
            library.display()
        ),
        "tauri = { version = \"2.13\", default-features = false, features = [\"wry\", \"x11\"], optional = true }\n"
            .to_owned(),
        "[build-dependencies]\ntauri-build = \"2\"\n".to_owned(),
        "[features]\ndefault = [\"desktop\"]\ndesktop = [\"pravel-app/desktop\", \"dep:tauri\"]\n".to_owned(),
        "[[bin]]\nname = \"cat-toys\"\npath = \"src/main.rs\"\nrequired-features = [\"desktop\"]\n".to_owned(),
    ] {
        assert!(manifest.contains(&expected), "{expected}\n{manifest}");
    }
    let config: serde_json::Value = serde_json::from_str(&sandbox.read("tauri.conf.json")).unwrap();
    assert_eq!(config["productName"], "cat-toys");
    assert_eq!(config["version"], "0.1.0");
    assert_eq!(config["identifier"], "com.example.cat-toys");
    assert_eq!(config["build"]["frontendDist"], "ui");
    assert_eq!(
        config["app"]["security"]["csp"],
        "default-src 'self'; connect-src ipc: http://ipc.localhost"
    );
    assert!(sandbox.read("src/main.rs").contains(
        "#![cfg_attr(not(debug_assertions), windows_subsystem = \"windows\")]\n\nuse cat_toys::app_module::AppModule;"
    ));
    assert!(sandbox.read("src/lib.rs").contains("pub mod app_commands;"));
    let module = sandbox.read("src/app_module.rs");
    assert!(
        module.contains("controllers = [AppController, AppCommands]"),
        "{module}"
    );
    assert!(sandbox.read(".gitignore").ends_with("/gen/schemas\n"));

    let before = sandbox.snapshot();
    let stdout = sandbox.add();
    assert!(
        !stdout.contains("created") && !stdout.contains("updated"),
        "{stdout}"
    );
    assert!(!stdout.contains("not changed"), "{stdout}");
    assert!(!stdout.contains("identifier"), "{stdout}");
    assert_eq!(sandbox.snapshot(), before);
}

/// AP 6.1: a `main.rs` of the user's own is not touched, and what to write is printed.
#[test]
fn add_app_keeps_an_edited_main() {
    let sandbox = Sandbox::new("main");
    let main = sandbox.read("src/main.rs").replace("3000", "4000");
    sandbox.write("src/main.rs", &main);
    let stdout = sandbox.add();
    assert_eq!(sandbox.read("src/main.rs"), main);
    assert!(
        stdout.contains("not changed: src/main.rs") && stdout.contains("#[pravel_app::main("),
        "{stdout}"
    );
}

/// AP 6.1: an existing `[features]` and an existing file are left alone, and the lines to add are printed.
#[test]
fn add_app_keeps_existing_features_and_files() {
    let sandbox = Sandbox::new("features");
    let manifest = sandbox.read("Cargo.toml");
    sandbox.write(
        "Cargo.toml",
        &format!("{manifest}\n[features]\nextra = []\n"),
    );
    sandbox.write("build.rs", "fn main() {}\n");
    let main = sandbox.read("src/main.rs");
    let stdout = sandbox.add();
    let after = sandbox.read("Cargo.toml");
    assert!(after.contains("[features]\nextra = []\n"), "{after}");
    assert!(!after.contains("dep:tauri") && !after.contains("[[bin]]"));
    assert!(
        stdout.contains("desktop = [\"pravel-app/desktop\", \"dep:tauri\"]")
            && stdout.contains("required-features = [\"desktop\"]")
            && stdout.contains("not changed: build.rs"),
        "{stdout}"
    );
    assert_eq!(sandbox.read("build.rs"), "fn main() {}\n");
    assert_eq!(sandbox.read("src/main.rs"), main);
    assert!(
        stdout.contains("src/main.rs depends on Cargo.toml"),
        "{stdout}"
    );
    sandbox.assert_cargo_reads_it();
}

/// AP 6.1: what people have in a manifest already never makes one that Cargo refuses: a `tauri` that is not optional,
/// an inline `bin`, and `tauri-build` in a comment only.
#[test]
fn add_app_leaves_a_manifest_cargo_accepts() {
    let sandbox = Sandbox::new("optional");
    let manifest = sandbox.read("Cargo.toml");
    let main = sandbox.read("src/main.rs");
    let with_tauri = manifest.replace("[dependencies]\n", "[dependencies]\ntauri = \"2\"\n");
    sandbox.write("Cargo.toml", &with_tauri);
    let stdout = sandbox.add();
    let after = sandbox.read("Cargo.toml");
    assert!(
        !after.contains("dep:tauri") && !after.contains("[[bin]]"),
        "{after}"
    );
    assert!(stdout.contains("add `optional = true`"), "{stdout}");
    assert_eq!(sandbox.read("src/main.rs"), main);
    sandbox.assert_cargo_reads_it();

    let sandbox = Sandbox::new("inline-bin");
    let inline = "bin = [{ name = \"cat-toys\", path = \"src/main.rs\" }]\n";
    sandbox.write("Cargo.toml", &format!("{inline}{manifest}# tauri-build\n"));
    let stdout = sandbox.add();
    let after = sandbox.read("Cargo.toml");
    assert!(!after.contains("[[bin]]"), "{after}");
    assert!(
        after.contains("[build-dependencies]\ntauri-build = \"2\"\n"),
        "{after}"
    );
    assert!(stdout.contains("needs the feature `desktop`"), "{stdout}");
    assert_eq!(sandbox.read("src/main.rs"), main);
    sandbox.assert_cargo_reads_it();
}

/// AP 6.1: when Cargo refuses the result, every file is as before, `Cargo.lock` too, and Cargo's reason is shown.
#[test]
fn add_app_undoes_what_cargo_cannot_resolve() {
    // The real Cargo, offline: the folder given as `pravel-app` holds no package.
    let sandbox = Sandbox::new("unresolved");
    sandbox.cargo("#!/bin/sh\nexec \"$REAL_CARGO\" \"$@\"\n");
    let before = sandbox.snapshot();
    let (code, stdout, stderr) = sandbox.run("cat-toys", &["add", "app", "--path", "../library"]);
    assert_eq!(code, 1, "{stdout}{stderr}");
    assert!(
        stderr.contains("Nothing was changed. Cargo said:\n") && stderr.contains("library"),
        "{stderr}"
    );
    assert!(!stdout.contains("created"), "{stdout}");
    assert_eq!(sandbox.snapshot(), before);
    assert!(!sandbox.0.join("cat-toys/ui").exists());

    sandbox.cargo(REFUSES);
    sandbox.write("Cargo.lock", "old\n");
    let before = sandbox.snapshot();
    let (code, _, stderr) = sandbox.run("cat-toys", &["add", "app", "--path", "../library"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("no matching package named"), "{stderr}");
    assert_eq!(sandbox.snapshot(), before);
}

/// AP 6.1: a folder that is no package, another package beside `app` and a project without `pravel` change nothing.
#[test]
fn add_app_refuses_what_it_cannot_do() {
    let sandbox = Sandbox::new("refused");
    let before = sandbox.snapshot();
    for args in [
        &["add", "app", "--path", "../nowhere"][..],
        &["add", "app", "serde"],
        &["add", "pravel-app", "--dev"],
    ] {
        let (code, _, stderr) = sandbox.run("cat-toys", args);
        assert_eq!(code, 1, "{args:?}: {stderr}");
    }
    assert_eq!(sandbox.snapshot(), before);
    let manifest = sandbox.read("Cargo.toml");
    sandbox.write("Cargo.toml", &manifest.replace("\npravel = ", "\nother = "));
    let (code, _, stderr) = sandbox.run("cat-toys", &["add", "app", "--path", "../library"]);
    assert_eq!(code, 1);
    assert!(stderr.contains("needs a pravel application"), "{stderr}");
}

/// Runs clippy, warnings being errors, with `args` on a new application after `add app`, with the `pravel-app` next to this
/// repository, or in the folder `PRAVEL_APP_DIR`.
fn check_the_application(test: &str, args: &[&str]) {
    let repository = fs::canonicalize(Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")).unwrap();
    let library = std::env::var_os("PRAVEL_APP_DIR")
        .map_or_else(|| repository.join("../extensions/app"), PathBuf::from);
    let library = fs::canonicalize(library).unwrap();
    let sandbox = Sandbox::new(test);
    let status = Command::new(env!("CARGO_BIN_EXE_pravel"))
        .args(["add", "app", "--path", library.to_str().unwrap()])
        .current_dir(sandbox.0.join("cat-toys"))
        .env("CARGO", env!("CARGO"))
        .status()
        .unwrap();
    assert!(status.success());
    // `pravel-app` takes `pravel` from GitHub; the application has it from this copy, and both must be one crate.
    let patch = format!(
        "patch.\"{}\".pravel.path='{}'",
        env!("CARGO_PKG_REPOSITORY"),
        repository.join("crates/pravel").display()
    );
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("application");
    let status = Command::new(env!("CARGO"))
        .args(["clippy", "--all-targets", "--config", &patch])
        .args(args)
        .args(["--", "-D", "warnings"])
        .env("CARGO_TARGET_DIR", target)
        .current_dir(sandbox.0.join("cat-toys"))
        .status()
        .unwrap();
    assert!(status.success());
}

/// AP 8: what `add app` writes compiles without the window.
#[test]
#[ignore = "builds a whole application and needs pravel-app next to this repository"]
fn the_new_application_compiles_without_the_window() {
    check_the_application("check-plain", &["--no-default-features"]);
}

/// AP 8: what `add app` writes compiles with the window, `main.rs` included.
#[test]
#[ignore = "builds Tauri: needs WebKitGTK and pravel-app next to this repository"]
fn the_new_application_compiles_with_the_window() {
    check_the_application("check-window", &[]);
}

/// CG15: what `resource`, `provider` and `guard` write in a new application is formatted, passes `lint` and its tests,
/// answers `GET /cats`, and refuses it with a used guard that answers `Ok(false)`.
#[test]
#[ignore = "builds a whole application"]
fn cg15_a_generated_application_builds_and_answers() {
    let sandbox = Sandbox::new("generated");
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("generated");
    fs::remove_dir_all(&target).ok();
    let succeeds = |program: &str, args: &[&str]| {
        let status = Command::new(program)
            .args(args)
            .current_dir(sandbox.0.join("cat-toys"))
            .env("CARGO", env!("CARGO"))
            .env("CARGO_TARGET_DIR", &target)
            .env("CARGO_NET_OFFLINE", "true")
            .status()
            .unwrap();
        assert!(status.success(), "{program} {args:?}");
    };
    let pravel = env!("CARGO_BIN_EXE_pravel");
    let checks = || {
        succeeds(env!("CARGO"), &["fmt", "--check"]);
        succeeds(pravel, &["lint"]);
        succeeds(pravel, &["test"]);
    };
    let expects = |status: u16, text: &str| {
        let test = format!(
            r#"//! Calls the generated route.

use pravel_testing::{{Test, request}};

use cat_toys::app_module::AppModule;

/// `GET /cats` answers as expected.
#[tokio::test]
async fn get_cats() {{
    let module = Test::create_testing_module::<AppModule>()
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    app.init().await.unwrap();
    let response = request(&app).get("/cats").send().await.unwrap();
    assert_eq!(response.status.as_u16(), {status});
    let text = response.text();
    assert!(text.contains("{text}"), "{{text}}");
    app.close().await.unwrap();
}}
"#
        );
        sandbox.write("tests/cats.rs", &test);
        succeeds(pravel, &["test"]);
    };

    succeeds(pravel, &["generate", "resource", "cats"]);
    succeeds(pravel, &["generate", "provider", "cats-repository", "cats"]);
    succeeds(pravel, &["generate", "guard", "roles", "cats"]);
    checks();
    expects(200, "This action returns all cats");

    let change = |file: &str, old: &str, new: &str| {
        let text = sandbox.read(file);
        assert!(text.contains(old), "{file}: {text}");
        sandbox.write(file, &text.replace(old, new));
    };
    let controller = "src/cats/cats_controller.rs";
    change(
        controller,
        "use super::CatsService;\n",
        "use super::CatsService;\nuse super::guards::RolesGuard;\n",
    );
    change(
        controller,
        "#[controller(\"cats\")]\n",
        "#[controller(\"cats\")]\n#[use_guards(RolesGuard)]\n",
    );
    change("src/cats/guards/roles_guard.rs", "Ok(true)", "Ok(false)");
    expects(403, "Forbidden resource");
    checks();
    fs::remove_dir_all(&target).ok();
}
