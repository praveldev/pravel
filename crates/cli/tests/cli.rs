//! Runs the `pravel` binary on temporary folders: names, `new`, `generate` and the exit codes.
//!
//! Every test works in a folder of its own below the target folder and removes it at the end. Nothing here runs Cargo;
//! the check that a generated application builds is made by hand once per release (CP4).

// Clippy allows `unwrap` in test functions only, not in the helpers they share.
#![allow(clippy::unwrap_used)]

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

/// What a run of `pravel` printed and how it ended.
struct Run {
    /// The exit code.
    code: i32,
    /// Standard output.
    stdout: String,
    /// Standard error.
    stderr: String,
}

/// A folder below the target folder that is removed when the test ends.
struct Sandbox(PathBuf);

impl Sandbox {
    /// Creates an empty folder named after the test.
    fn new(test: &str) -> Self {
        let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("cli-{test}"));
        fs::remove_dir_all(&path).ok();
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    /// Runs `pravel` with these arguments in the folder `dir` below the sandbox (`""` for the sandbox itself).
    fn run_in(&self, dir: &str, args: &[&str]) -> Run {
        let output = Command::new(env!("CARGO_BIN_EXE_pravel"))
            .args(args)
            .current_dir(self.0.join(dir))
            .output()
            .unwrap();
        Run {
            code: output.status.code().unwrap(),
            stdout: String::from_utf8(output.stdout).unwrap(),
            stderr: String::from_utf8(output.stderr).unwrap(),
        }
    }

    /// Runs `pravel` in the sandbox itself.
    fn run(&self, args: &[&str]) -> Run {
        self.run_in("", args)
    }

    /// Reads a file below the sandbox.
    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.0.join(path)).unwrap()
    }

    /// Writes a file below the sandbox, replacing it.
    fn write(&self, path: &str, content: &str) {
        fs::write(self.0.join(path), content).unwrap();
    }

    /// Lists every file below the sandbox, with its content, in a stable order.
    fn snapshot(&self) -> Vec<(String, String)> {
        let mut found = Vec::new();
        collect(&self.0, &self.0, &mut found);
        found.sort();
        found
    }

    /// Creates the application `app` and returns the sandbox, ready to generate in `app`.
    fn with_app(test: &str) -> Self {
        let sandbox = Self::new(test);
        let run = sandbox.run(&["new", "app"]);
        assert_eq!(run.code, 0, "{}", run.stderr);
        sandbox
    }
}

impl Drop for Sandbox {
    /// Removes the folder.
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

/// Returns the absolute path of a folder as the CLI writes it: without the `\\?\` that Windows puts before it.
fn absolute(dir: &Path) -> PathBuf {
    let real = fs::canonicalize(dir).unwrap();
    let text = real.to_str().unwrap();
    PathBuf::from(text.strip_prefix(r"\\?\").unwrap_or(text))
}

/// Adds every file below `dir` to `found` as a path relative to `root` and its content.
fn collect(root: &Path, dir: &Path, found: &mut Vec<(String, String)>) {
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(root, &path, found);
        } else {
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            found.push((name, fs::read_to_string(&path).unwrap()));
        }
    }
}

/// CG5-a: the exit codes of wrong usage, help and version.
#[test]
fn cg5_a_exit_codes() {
    let sandbox = Sandbox::new("cg5-a");
    for args in [
        &[][..],
        &["frobnicate"],
        &["new"],
        &["new", "a", "b"],
        &["new", "a", "--pravel"],
        &["new", "a", "--what"],
        &["generate"],
        &["generate", "module"],
        &["g", "wat", "x"],
        &["g", "mo", "x", "y"],
    ] {
        let run = sandbox.run(args);
        assert_eq!(run.code, 2, "{args:?}");
        assert!(run.stderr.starts_with("error: "), "{args:?}");
        assert!(run.stderr.contains("Usage:"), "{args:?}");
    }
    for args in [["--help"], ["--version"]] {
        let run = sandbox.run(&args);
        assert_eq!(run.code, 0);
        assert!(run.stderr.is_empty());
    }
    assert!(
        sandbox
            .run(&["--help"])
            .stdout
            .contains("pravel generate controller <name>")
    );
    assert_eq!(
        sandbox.run(&["--version"]).stdout,
        format!("pravel {}\n", env!("CARGO_PKG_VERSION"))
    );
    assert!(sandbox.snapshot().is_empty());
}

/// CN1-b: text that is not a name fails with exit code 1 and writes nothing.
#[test]
fn cn1_b_bad_names_write_nothing() {
    let sandbox = Sandbox::with_app("cn1-b");
    let before = sandbox.snapshot();
    for name in ["", "2cats", "-x", "../x", "a/b", "é", "a b"] {
        let run = sandbox.run_in("app", &["generate", "module", name]);
        assert_eq!(run.code, 1, "{name}");
        assert!(
            run.stderr.contains("is not a name"),
            "{name}: {}",
            run.stderr
        );
        let run = sandbox.run(&["new", name]);
        assert_eq!(run.code, 1, "{name}");
    }
    let run = sandbox.run_in("app", &["g", "mo", "../x"]);
    assert_eq!(
        run.stderr,
        "error: `../x` is not a name. Use letters, digits, `-` and `_`, starting with a letter\n"
    );
    assert_eq!(sandbox.snapshot(), before);
}

/// CN2-a: keywords and the names of crates the application depends on are refused.
#[test]
fn cn2_a_keywords_and_reserved_crates() {
    let sandbox = Sandbox::with_app("cn2-a");
    let before = sandbox.snapshot();
    for name in ["test", "pravel", "core", "std", "alloc", "async", "tokio"] {
        assert_eq!(sandbox.run(&["new", name]).code, 1, "new {name}");
    }
    assert_eq!(
        sandbox.run_in("app", &["generate", "module", "async"]).code,
        1
    );
    assert_eq!(sandbox.snapshot(), before);
}

/// CP1-a: `--pravel` takes a copy of the repository; another folder is an error; without it the checkout is used.
#[test]
fn cp1_a_where_pravel_comes_from() {
    let sandbox = Sandbox::new("cp1-a");
    fs::create_dir_all(sandbox.0.join("copy/crates/pravel")).unwrap();
    sandbox.write("copy/crates/pravel/Cargo.toml", "");
    fs::create_dir_all(sandbox.0.join("other")).unwrap();
    let copy = absolute(&sandbox.0.join("copy"));

    let run = sandbox.run(&["new", "one", "--pravel", "copy"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let toml = sandbox.read("one/Cargo.toml");
    assert!(
        toml.contains(&format!(
            "pravel = {{ path = '{}' }}",
            copy.join("crates").join("pravel").display()
        )),
        "{toml}"
    );
    assert!(toml.contains(&format!(
        "pravel-testing = {{ path = '{}' }}",
        copy.join("crates").join("testing").display()
    )));
    assert!(run.stdout.contains(&format!(
        "uses pravel from `{}`: this path is valid on this machine only",
        copy.display()
    )));

    let run = sandbox.run(&["new", "two", "--pravel", "other"]);
    assert_eq!(run.code, 1);
    assert!(
        run.stderr
            .contains("`other` is not a copy of the pravel repository"),
        "{}",
        run.stderr
    );
    assert!(!sandbox.0.join("two").exists());

    let checkout = absolute(&Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(".."));
    let run = sandbox.run(&["new", "three"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let toml = sandbox.read("three/Cargo.toml");
    assert!(
        toml.contains(&format!(
            "pravel = {{ path = '{}' }}",
            checkout.join("crates").join("pravel").display()
        )),
        "{toml}"
    );
}

/// CP3-a: an empty folder is used, a folder with a file is refused and stays as it is.
#[test]
fn cp3_a_existing_folders() {
    let sandbox = Sandbox::new("cp3-a");
    fs::create_dir(sandbox.0.join("empty")).unwrap();
    let run = sandbox.run(&["new", "empty"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(sandbox.0.join("empty/src/main.rs").is_file());

    fs::create_dir(sandbox.0.join("full")).unwrap();
    sandbox.write("full/keep.txt", "mine");
    let before = sandbox.snapshot();
    let run = sandbox.run(&["new", "full"]);
    assert_eq!(run.code, 1);
    assert_eq!(
        run.stderr,
        "error: `full` already exists and is not empty. Nothing was changed\n"
    );
    assert_eq!(sandbox.snapshot(), before);
}

/// `new`: the files of section 5.3, a library name that follows the package name, and `CatToys` becoming `cat-toys`.
#[test]
fn new_creates_the_application() {
    let sandbox = Sandbox::new("new");
    let run = sandbox.run(&["new", "CatToys"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let names: Vec<String> = sandbox
        .snapshot()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    let expected = [
        ".claude/skills/.pravel.json",
        ".claude/skills/pravel/SKILL.md",
        ".gitignore",
        ".vscode/settings.json",
        "AGENTS.md",
        "CLAUDE.md",
        "Cargo.toml",
        "src/app_controller.rs",
        "src/app_module.rs",
        "src/app_service.rs",
        "src/lib.rs",
        "src/main.rs",
        "tests/app.rs",
    ];
    let expected: Vec<String> = expected
        .iter()
        .map(|name| format!("cat-toys/{name}"))
        .collect();
    assert_eq!(names, expected);
    assert!(
        sandbox
            .read("cat-toys/Cargo.toml")
            .contains("name = \"cat-toys\"")
    );
    assert!(
        sandbox
            .read("cat-toys/src/main.rs")
            .contains("use cat_toys::app_module::AppModule;")
    );
    assert!(
        sandbox
            .read("cat-toys/tests/app.rs")
            .contains("use cat_toys::app_module::AppModule;")
    );
    assert_eq!(sandbox.read("cat-toys/.gitignore"), "/target\n");
    // AS1: Claude Code reads `CLAUDE.md`, other assistants `AGENTS.md`, and both lead to the skill.
    assert_eq!(sandbox.read("cat-toys/CLAUDE.md"), "@AGENTS.md\n");
    let agents = sandbox.read("cat-toys/AGENTS.md");
    assert!(
        agents.contains("(.claude/skills/pravel/SKILL.md)"),
        "{agents}"
    );
    // One `impl` block with its constructor; no `struct` and no `&self` where the macro adds it.
    let controller = sandbox.read("cat-toys/src/app_controller.rs");
    assert!(
        controller.contains("impl AppController {\n    fn constructor(app_service: AppService);"),
        "{controller}"
    );
    assert!(
        controller.contains("pub fn get_hello() -> String {\n        self.app_service.get_hello()"),
        "{controller}"
    );
    let service = sandbox.read("cat-toys/src/app_service.rs");
    assert!(
        service.contains("#[injectable]\nimpl AppService {\n    /// Returns the greeting."),
        "{service}"
    );
    assert!(!controller.contains("pub struct") && !service.contains("pub struct"));
    let settings = sandbox.read("cat-toys/.vscode/settings.json");
    for hidden in ["Cargo.toml", "Cargo.lock", "target"] {
        assert!(
            settings.contains(&format!("\"{hidden}\": true")),
            "{settings}"
        );
    }
    assert_eq!(
        run.stdout
            .lines()
            .filter(|line| line.contains("hidden in VS Code"))
            .count(),
        1
    );
    let manifest = sandbox.read("cat-toys/Cargo.toml");
    let (dependencies, dev) = manifest.split_once("[dev-dependencies]").unwrap();
    assert!(
        !dependencies.contains("tokio") && !manifest.contains("rust-version"),
        "{manifest}"
    );
    assert!(
        dev.contains("tokio") && dev.contains("pravel-testing"),
        "{manifest}"
    );
    assert!(run.stdout.contains("created  cat-toys/src/lib.rs"));
    assert!(
        run.stdout
            .ends_with("  cd cat-toys\n  pravel start\n  pravel test\n"),
        "{}",
        run.stdout
    );
    for (name, content) in sandbox.snapshot() {
        assert!(!content.contains('\r') && content.ends_with('\n'), "{name}");
    }
}

/// `generate` without a package at hand.
#[test]
fn generate_needs_a_package() {
    let sandbox = Sandbox::new("no-package");
    let run = sandbox.run(&["g", "mo", "cats"]);
    assert_eq!(run.code, 1);
    assert_eq!(run.stderr, "error: no `Cargo.toml` here\n");
    assert!(sandbox.snapshot().is_empty());
}

/// The three generators in a row give the files and registrations of section 5.4.
#[test]
fn generators_create_and_register() {
    let sandbox = Sandbox::with_app("generators");
    let run = sandbox.run_in("app", &["generate", "module", "cat-toys"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stdout
            .contains("created  src/cat_toys/mod.rs\ncreated  src/cat_toys/cat_toys_module.rs\n")
    );
    assert_eq!(sandbox.run_in("app", &["g", "co", "CatToys"]).code, 0);
    assert_eq!(sandbox.run_in("app", &["g", "s", "catToys"]).code, 0);
    assert_eq!(
        sandbox.read("app/src/lib.rs").lines().last(),
        Some("pub mod cat_toys;")
    );
    let app_module = sandbox.read("app/src/app_module.rs");
    assert!(
        app_module.contains("use crate::cat_toys::CatToysModule;\nuse crate::{app_controller"),
        "{app_module}"
    );
    assert!(
        app_module.contains("providers = [AppService], imports = [CatToysModule])]"),
        "{app_module}"
    );
    assert_eq!(
        sandbox.read("app/src/cat_toys/mod.rs"),
        "//! The cat_toys feature. This file lists the files of the folder and exports their types, like an `index.ts`.\n\n\
         pub mod cat_toys_controller;\npub mod cat_toys_module;\npub mod cat_toys_service;\n\n\
         pub use self::cat_toys_controller::CatToysController;\npub use self::cat_toys_module::CatToysModule;\n\
         pub use self::cat_toys_service::CatToysService;\n"
    );
    assert_eq!(
        sandbox.read("app/src/cat_toys/cat_toys_module.rs"),
        "//! Module of the cat_toys feature.\n\nuse pravel::prelude::*;\n\nuse super::CatToysController;\nuse super::CatToysService;\n\n\
         /// Owns the cat_toys feature.\n#[module(controllers = [CatToysController], providers = [CatToysService])]\npub struct CatToysModule;\n"
    );
    assert!(
        sandbox
            .read("app/src/cat_toys/cat_toys_controller.rs")
            .contains("#[controller(\"cat-toys\")]\nimpl CatToysController {}")
    );
    let service = sandbox.read("app/src/cat_toys/cat_toys_service.rs");
    assert!(
        service.contains("#[injectable]\nimpl CatToysService {}"),
        "{service}"
    );
    assert!(!service.contains("pub struct"), "{service}");
}

/// CG1-a: a controller or service needs its module, and the error names the command.
#[test]
fn cg1_a_needs_the_module() {
    let sandbox = Sandbox::with_app("cg1-a");
    let before = sandbox.snapshot();
    for kind in ["controller", "service"] {
        let run = sandbox.run_in("app", &["generate", kind, "cats"]);
        assert_eq!(run.code, 1);
        assert_eq!(
            run.stderr,
            "error: there is no module `cats`. Create it first: pravel generate module cats\n"
        );
    }
    assert_eq!(sandbox.snapshot(), before);
}

/// CG6-a: a module named like the root module is refused, whatever the spelling, and nothing is changed. The
/// generators that need that module are refused too, since the module cannot exist.
#[test]
fn cg6_a_the_root_module_is_not_a_feature() {
    let sandbox = Sandbox::with_app("cg6-a");
    let before = sandbox.snapshot();
    for name in ["app", "App"] {
        let run = sandbox.run_in("app", &["g", "mo", name]);
        assert_eq!(run.code, 1, "{name}");
        assert_eq!(
            run.stderr,
            "error: `src/app_module.rs` declares `AppModule` already, so the new module would clash with it. \
             Nothing was changed. Choose another name\n"
        );
        assert_eq!(run.stdout, "");
    }
    for kind in ["co", "s"] {
        let run = sandbox.run_in("app", &["g", kind, "app"]);
        assert_eq!(run.code, 1, "{kind}");
        assert!(
            run.stderr.contains("there is no module `app`"),
            "{}",
            run.stderr
        );
    }
    assert_eq!(sandbox.snapshot(), before);
}

/// CG6-b: a controller or service whose class is declared in the module file or in `mod.rs` is refused, and nothing
/// is changed. Names that only look alike are generated.
#[test]
fn cg6_b_a_declared_class_is_not_generated_again() {
    let sandbox = Sandbox::with_app("cg6-b");
    assert_eq!(sandbox.run_in("app", &["g", "mo", "cats"]).code, 0);
    let module = std::fs::read_to_string(sandbox.0.join("app/src/cats/cats_module.rs")).unwrap();
    sandbox.write(
        "app/src/cats/cats_module.rs",
        &format!("{module}\npub struct CatsController;\n"),
    );
    let mod_rs = std::fs::read_to_string(sandbox.0.join("app/src/cats/mod.rs")).unwrap();
    sandbox.write(
        "app/src/cats/mod.rs",
        &format!("{mod_rs}\n#[injectable]\nimpl CatsService {{}}\n"),
    );
    let before = sandbox.snapshot();
    for (kind, file, class) in [
        ("co", "src/cats/cats_module.rs", "CatsController"),
        ("s", "src/cats/mod.rs", "CatsService"),
    ] {
        let run = sandbox.run_in("app", &["g", kind, "cats"]);
        assert_eq!(run.code, 1, "{kind}: {}", run.stderr);
        assert!(
            run.stderr
                .starts_with(&format!("error: `{file}` declares `{class}` already")),
            "{}",
            run.stderr
        );
        assert_eq!(sandbox.snapshot(), before, "{kind}");
    }
    // A name that is only imported is no clash, and neither is a similar name.
    assert_eq!(sandbox.run_in("app", &["g", "mo", "app-cats"]).code, 0);
    assert_eq!(sandbox.run_in("app", &["g", "co", "app-cats"]).code, 0);
}

/// Puts `line` after the first line of `text`, which is an inner doc comment that nothing may precede.
fn after_doc(text: &str, line: &str) -> String {
    text.replacen('\n', &format!("\n{line}\n"), 1)
}

/// CG6-c: a name that a top-level `use` brings in from another path, also under a rename, is refused, and nothing is
/// changed; the line that the command adds itself is no clash.
#[test]
fn cg6_c_an_import_from_another_path_is_refused() {
    let sandbox = Sandbox::with_app("cg6-c");
    let app_module = sandbox.read("app/src/app_module.rs");
    for line in [
        "use crate::legacy::CatsModule;",
        "use legacy::Old as CatsModule;",
    ] {
        sandbox.write("app/src/app_module.rs", &after_doc(&app_module, line));
        let before = sandbox.snapshot();
        let run = sandbox.run_in("app", &["g", "mo", "cats"]);
        assert_eq!(run.code, 1, "{line}: {}", run.stderr);
        assert_eq!(
            run.stderr,
            "error: `src/app_module.rs` imports `CatsModule` from another path already, so the new module would not \
             be the one registered. Nothing was changed. Choose another name, or remove that `use`\n"
        );
        assert_eq!(sandbox.snapshot(), before, "{line}");
    }
    // The line that the command adds is no clash: a repeated edit still works.
    sandbox.write(
        "app/src/app_module.rs",
        &after_doc(&app_module, "use crate::cats::CatsModule;"),
    );
    assert_eq!(sandbox.run_in("app", &["g", "mo", "cats"]).code, 0);
    sandbox.write("app/src/app_module.rs", &app_module);
}

/// CG6-d: the same for the file of a module and `mod.rs`, for a controller and a service.
#[test]
fn cg6_d_a_renamed_export_is_refused() {
    let sandbox = Sandbox::with_app("cg6-d");
    assert_eq!(sandbox.run_in("app", &["g", "mo", "cats"]).code, 0);
    let module = sandbox.read("app/src/cats/cats_module.rs");
    let mod_rs = sandbox.read("app/src/cats/mod.rs");
    sandbox.write(
        "app/src/cats/mod.rs",
        &format!("{mod_rs}\npub use legacy::Old as CatsService;\n"),
    );
    sandbox.write(
        "app/src/cats/cats_module.rs",
        &after_doc(&module, "use crate::legacy::CatsController;"),
    );
    let before = sandbox.snapshot();
    for (kind, file, class) in [
        ("s", "src/cats/mod.rs", "CatsService"),
        ("co", "src/cats/cats_module.rs", "CatsController"),
    ] {
        let run = sandbox.run_in("app", &["g", kind, "cats"]);
        assert_eq!(run.code, 1, "{kind}: {}", run.stderr);
        assert!(
            run.stderr.starts_with(&format!(
                "error: `{file}` imports `{class}` from another path already"
            )),
            "{}",
            run.stderr
        );
        assert_eq!(sandbox.snapshot(), before, "{kind}");
    }
}

/// CG2-a: the same generator twice is refused the second time and no file changes.
#[test]
fn cg2_a_second_run_changes_nothing() {
    let sandbox = Sandbox::with_app("cg2-a");
    for args in [["g", "mo", "cats"], ["g", "co", "cats"], ["g", "s", "cats"]] {
        assert_eq!(sandbox.run_in("app", &args).code, 0);
        let before = sandbox.snapshot();
        let run = sandbox.run_in("app", &args);
        assert_eq!(run.code, 1, "{args:?}");
        assert!(
            run.stderr.contains("already exists. Nothing was changed"),
            "{}",
            run.stderr
        );
        assert_eq!(sandbox.snapshot(), before, "{args:?}");
    }
    sandbox.write("app/src/other.rs", "");
    sandbox.write("app/src/plain.rs", "");
    assert_eq!(sandbox.run_in("app", &["g", "mo", "plain"]).code, 1);
}

/// CG3-b: a controller that is exported and listed already is not listed or exported twice.
#[test]
fn cg3_b_registered_names_are_not_added_again() {
    let sandbox = Sandbox::with_app("cg3-b");
    assert_eq!(sandbox.run_in("app", &["g", "mo", "cats"]).code, 0);
    let module = sandbox.read("app/src/cats/cats_module.rs");
    fs::remove_file(sandbox.0.join("app/src/cats/cats_module.rs")).unwrap();
    sandbox.write(
        "app/src/cats/cats_module.rs",
        &module.replace("#[module()]", "#[module(controllers = [CatsController])]"),
    );
    sandbox.write(
        "app/src/cats/mod.rs",
        &format!(
            "{}pub mod cats_controller;\npub use self::cats_controller::CatsController;\n",
            sandbox.read("app/src/cats/mod.rs")
        ),
    );
    let before = sandbox.read("app/src/cats/mod.rs");
    let run = sandbox.run_in("app", &["g", "co", "cats"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(sandbox.read("app/src/cats/mod.rs"), before);
    assert!(
        !run.stdout.contains("updated  src/cats/mod.rs"),
        "{}",
        run.stdout
    );
    let after = sandbox.read("app/src/cats/cats_module.rs");
    assert_eq!(after.matches("CatsController").count(), 2, "{after}");
    assert!(after.contains("use super::CatsController;"), "{after}");
}

/// CG4-a: what cannot be edited is left alone, the new file is created, the lines to add are printed, and exit code 0.
#[test]
fn cg4_a_unsafe_edits_print_what_to_add() {
    let cases: [(&str, &str, &str); 4] = [
        (
            "hand-written",
            "use pravel::prelude::*;\npub struct CatsModule;\nimpl Module for CatsModule { type Imports = (); }\n",
            "contains a hand-written `impl Module`",
        ),
        (
            "two",
            "#[module()]\nstruct A;\n#[module()]\nstruct B;\n",
            "has no single `#[module(..)]` struct",
        ),
        ("syntax", "#[module(\nstruct A;\n", "does not parse as Rust"),
        (
            "bom",
            "\u{feff}#[module()]\nstruct A;\n",
            "starts with a byte order mark",
        ),
    ];
    for (label, content, reason) in cases {
        let sandbox = Sandbox::with_app(&format!("cg4-a-{label}"));
        assert_eq!(sandbox.run_in("app", &["g", "mo", "cats"]).code, 0);
        sandbox.write("app/src/cats/cats_module.rs", content);
        let run = sandbox.run_in("app", &["g", "s", "cats"]);
        assert_eq!(run.code, 0, "{label}: {}", run.stderr);
        assert!(
            run.stdout.contains("created  src/cats/cats_service.rs\n"),
            "{label}"
        );
        assert!(
            run.stdout
                .contains(&format!("not changed: src/cats/cats_module.rs {reason}")),
            "{label}: {}",
            run.stdout
        );
        assert!(
            run.stdout.contains(
                "Add this yourself:\n    use super::CatsService;\n    providers = [CatsService]\n"
            ),
            "{label}: {}",
            run.stdout
        );
        assert_eq!(
            sandbox.read("app/src/cats/cats_module.rs"),
            content,
            "{label}"
        );
        assert!(
            sandbox
                .read("app/src/cats/mod.rs")
                .contains("pub use self::cats_service::CatsService;")
        );
    }
}

/// CG4-a: a module file that cannot be edited stops its dependants: a missing `app_module.rs` is told, not an error.
#[test]
fn cg4_a_missing_registration_target() {
    let sandbox = Sandbox::with_app("cg4-a-missing");
    fs::remove_file(sandbox.0.join("app/src/app_module.rs")).unwrap();
    let run = sandbox.run_in("app", &["g", "mo", "cats"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(run.stdout.contains("not changed: src/app_module.rs does not exist. Add this yourself:\n    use crate::cats::CatsModule;\n    imports = [CatsModule]\n"), "{}", run.stdout);
    assert!(sandbox.read("app/src/lib.rs").contains("pub mod cats;"));
    sandbox.write("app/src/cats/mod.rs", "pub mod x { }\nfn broken( {\n");
    let run = sandbox.run_in("app", &["g", "co", "cats"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stdout
            .contains("not changed: src/cats/mod.rs does not parse as Rust"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout
            .contains("not changed: src/cats/cats_module.rs depends on src/cats/mod.rs"),
        "{}",
        run.stdout
    );
    assert!(
        !sandbox
            .read("app/src/cats/cats_module.rs")
            .contains("CatsController")
    );
}

/// `generate` with `src/main.rs` as the crate root and CRLF line ends keeps both.
#[test]
fn main_rs_root_and_crlf_files() {
    let sandbox = Sandbox::with_app("crlf");
    fs::remove_file(sandbox.0.join("app/src/lib.rs")).unwrap();
    sandbox.write(
        "app/src/main.rs",
        "//! é\r\n\r\nmod app_module;\r\n\r\nfn main() {}\r\n",
    );
    let app_module = sandbox.read("app/src/app_module.rs").replace('\n', "\r\n");
    sandbox.write("app/src/app_module.rs", &app_module);
    let run = sandbox.run_in("app", &["g", "mo", "cats"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        sandbox.read("app/src/main.rs"),
        "//! é\r\n\r\nmod app_module;\r\npub mod cats;\r\n\r\nfn main() {}\r\n"
    );
    let after = sandbox.read("app/src/app_module.rs");
    assert!(
        after.contains("use crate::cats::CatsModule;\r\nuse crate::{"),
        "{after:?}"
    );
    assert!(after.contains("imports = [CatsModule])]\r\n"), "{after:?}");
    assert_eq!(after.matches('\n').count(), after.matches("\r\n").count());
}

/// CP6: inside a workspace that does not list the new folder, `new` says what to add; a workspace that lists it, by a
/// name or a pattern, gets no note.
#[test]
fn cp6_b_new_inside_a_workspace() {
    let sandbox = Sandbox::new("cp6-b");
    sandbox.write("Cargo.toml", "[workspace]\nmembers = [\"apps/*\"]\n");
    let run = sandbox.run(&["new", "outside"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stdout
            .contains("note: `outside` is inside the workspace of `"),
        "{}",
        run.stdout
    );
    assert!(run.stdout.contains("Add \"outside\" to `members` there, or an empty `[workspace]` table to `outside/Cargo.toml`"));
    fs::create_dir_all(sandbox.0.join("apps")).unwrap();
    let run = sandbox.run_in("apps", &["new", "inside"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(!run.stdout.contains("note:"), "{}", run.stdout);
}

/// CG7-a: every mistake in the arguments of the new generators exits with 2, says what is wrong and writes nothing.
#[test]
fn cg7_a_arguments_of_the_generators() {
    let sandbox = Sandbox::with_app("cg7-a");
    let before = sandbox.snapshot();
    let needs_feature = |kind: &str| {
        format!(
            "`generate {kind}` needs the feature to put it into: pravel generate {kind} <name> <feature>"
        )
    };
    let cases: [(&[&str], String); 9] = [
        (
            &["generate"],
            "`generate` needs module, controller, service, provider, guard or resource".to_owned(),
        ),
        (&["g", "pr"], "`generate` needs a name".to_owned()),
        (&["g", "res"], "`generate` needs a name".to_owned()),
        (&["generate", "provider", "a"], needs_feature("provider")),
        (&["g", "pr", "a"], needs_feature("provider")),
        (&["g", "gu", "a"], needs_feature("guard")),
        (
            &["g", "pr", "a", "b", "c"],
            "unexpected argument `c`".to_owned(),
        ),
        (
            &["g", "gu", "a", "b", "c"],
            "unexpected argument `c`".to_owned(),
        ),
        (
            &["g", "res", "a", "b"],
            "unexpected argument `b`".to_owned(),
        ),
    ];
    for (args, message) in cases {
        let run = sandbox.run_in("app", args);
        assert_eq!(run.code, 2, "{args:?}");
        assert!(
            run.stderr
                .starts_with(&format!("error: {message}\n\nUsage:")),
            "{args:?}: {}",
            run.stderr
        );
    }
    let help = sandbox.run(&["--help"]).stdout;
    for line in [
        "pravel generate provider <name> <feature>   alias: g pr",
        "pravel generate guard <name> <feature>      alias: g gu",
        "pravel generate resource <name>             alias: g res",
    ] {
        assert!(help.contains(line), "{help}");
    }
    assert_eq!(sandbox.snapshot(), before);
}

/// CG7-b: the aliases `res`, `pr` and `gu` work, and a feature that is no name is refused without writing (CN1).
#[test]
fn cg7_b_aliases_and_bad_features() {
    let sandbox = Sandbox::with_app("cg7-b");
    let before = sandbox.snapshot();
    for kind in ["pr", "gu"] {
        let run = sandbox.run_in("app", &["g", kind, "roles", "../x"]);
        assert_eq!(run.code, 1, "{kind}");
        assert!(
            run.stderr.contains("`../x` is not a name"),
            "{}",
            run.stderr
        );
    }
    assert_eq!(sandbox.snapshot(), before);
    let cases: [(&[&str], &[&str]); 3] = [
        (
            &["g", "res", "cats"],
            &[
                "src/cats/mod.rs",
                "src/cats/cats_module.rs",
                "src/cats/cats_controller.rs",
                "src/cats/cats_service.rs",
            ],
        ),
        (&["g", "pr", "store", "cats"], &["src/cats/store.rs"]),
        (
            &["g", "gu", "roles", "cats"],
            &["src/cats/guards/roles_guard.rs", "src/cats/guards/mod.rs"],
        ),
    ];
    for (args, files) in cases {
        let run = sandbox.run_in("app", args);
        assert_eq!(run.code, 0, "{args:?}: {}", run.stderr);
        let created: Vec<&str> = run
            .stdout
            .lines()
            .filter_map(|line| line.strip_prefix("created  "))
            .collect();
        assert_eq!(created, files, "{args:?}");
    }
}

/// CG8-a, CG9-a: a provider keeps its name, and is exported and listed in the module of the feature.
#[test]
fn cg8_a_provider_keeps_its_name_and_is_registered() {
    let sandbox = Sandbox::with_app("cg8-a");
    assert_eq!(sandbox.run_in("app", &["g", "mo", "cats"]).code, 0);
    let run = sandbox.run_in("app", &["generate", "provider", "cats-repository", "cats"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        run.stdout,
        "created  src/cats/cats_repository.rs\nupdated  src/cats/mod.rs\nupdated  src/cats/cats_module.rs\n"
    );
    assert_eq!(
        sandbox.read("app/src/cats/cats_repository.rs"),
        "//! `CatsRepository`, a provider of the cats feature.\n\nuse pravel::prelude::*;\n\n\
         /// A provider of the cats feature.\n#[injectable]\nimpl CatsRepository {}\n"
    );
    let mod_rs = sandbox.read("app/src/cats/mod.rs");
    assert!(mod_rs.contains("pub mod cats_repository;\n"), "{mod_rs}");
    assert!(
        mod_rs.contains("pub use self::cats_repository::CatsRepository;\n"),
        "{mod_rs}"
    );
    let module = sandbox.read("app/src/cats/cats_module.rs");
    assert!(module.contains("use super::CatsRepository;\n"), "{module}");
    assert!(module.contains("providers = [CatsRepository]"), "{module}");
}

/// CG9-b: without the module nothing changes; a module file without `#[module]` is left alone and the note says what to
/// add.
#[test]
fn cg9_b_provider_without_a_usable_module() {
    let sandbox = Sandbox::with_app("cg9-b");
    let before = sandbox.snapshot();
    let run = sandbox.run_in("app", &["g", "pr", "store", "cats"]);
    assert_eq!(run.code, 1);
    assert_eq!(
        run.stderr,
        "error: there is no module `cats`. Create it first: pravel generate module cats\n"
    );
    assert_eq!(sandbox.snapshot(), before);

    assert_eq!(sandbox.run_in("app", &["g", "mo", "cats"]).code, 0);
    sandbox.write("app/src/cats/cats_module.rs", "pub struct CatsModule;\n");
    let run = sandbox.run_in("app", &["g", "pr", "store", "cats"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(run.stdout.contains("created  src/cats/store.rs\n"));
    assert!(
        run.stdout.contains(
            "not changed: src/cats/cats_module.rs has no single `#[module(..)]` struct. Add this yourself:\n    \
             use super::Store;\n    providers = [Store]\n"
        ),
        "{}",
        run.stdout
    );
    assert_eq!(
        sandbox.read("app/src/cats/cats_module.rs"),
        "pub struct CatsModule;\n"
    );
}

/// CG10-a, CG11-a: the first guard creates `guards/mod.rs`, the second changes it, no module changes, and the note is
/// the last line.
#[test]
fn cg10_a_guards_of_a_feature() {
    let sandbox = Sandbox::with_app("cg10-a");
    assert_eq!(sandbox.run_in("app", &["g", "mo", "cats"]).code, 0);
    let module = sandbox.read("app/src/cats/cats_module.rs");
    let run = sandbox.run_in("app", &["g", "guard", "roles", "cats"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        run.stdout,
        "created  src/cats/guards/roles_guard.rs\ncreated  src/cats/guards/mod.rs\nupdated  src/cats/mod.rs\n\
         note: it does nothing until it is used: #[use_guards(RolesGuard)] on a controller or a route\n"
    );
    assert_eq!(
        sandbox.read("app/src/cats/guards/mod.rs"),
        "//! Guards of the cats feature.\n\npub mod roles_guard;\n\npub use self::roles_guard::RolesGuard;\n"
    );
    assert_eq!(
        sandbox.read("app/src/cats/guards/roles_guard.rs"),
        "//! `RolesGuard`, a guard of the cats feature.\n\nuse pravel::prelude::*;\n\n\
         /// Decides who may call the routes it is used on. It lets everybody in until `can_activate` is written.\n\
         #[injectable]\nimpl CanActivate for RolesGuard {\n    /// Allows every request.\n    \
         async fn can_activate(_ctx: &ExecutionContext) -> Result<bool> {\n        Ok(true)\n    }\n}\n"
    );
    let run = sandbox.run_in("app", &["g", "gu", "auth", "cats"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stdout.contains("updated  src/cats/guards/mod.rs\n")
            && run.stdout.ends_with(
                "note: it does nothing until it is used: #[use_guards(AuthGuard)] on a controller or a route\n"
            ),
        "{}",
        run.stdout
    );
    let guards = sandbox.read("app/src/cats/guards/mod.rs");
    assert!(
        guards.contains("pub mod auth_guard;\npub mod roles_guard;\n")
            && guards.contains(
                "pub use self::auth_guard::AuthGuard;\npub use self::roles_guard::RolesGuard;\n"
            ),
        "{guards}"
    );
    let mod_rs = sandbox.read("app/src/cats/mod.rs");
    assert_eq!(mod_rs.matches("mod guards;").count(), 1, "{mod_rs}");
    assert_eq!(sandbox.read("app/src/cats/cats_module.rs"), module);
}

/// CG10-b: a folder without a module holds a guard, a private `mod guards;` is not declared again, and a folder without
/// `mod.rs` is refused.
#[test]
fn cg10_b_a_folder_without_a_module() {
    let sandbox = Sandbox::with_app("cg10-b");
    let before = sandbox.snapshot();
    let run = sandbox.run_in("app", &["g", "gu", "roles", "common"]);
    assert_eq!(run.code, 1);
    assert_eq!(
        run.stderr,
        "error: there is no `src/common/mod.rs`. Create the feature first: pravel generate module common\n"
    );
    assert_eq!(sandbox.snapshot(), before);

    fs::create_dir_all(sandbox.0.join("app/src/common")).unwrap();
    sandbox.write("app/src/common/mod.rs", "mod guards;\n");
    let run = sandbox.run_in("app", &["g", "gu", "roles", "common"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(sandbox.read("app/src/common/mod.rs"), "mod guards;\n");
    assert!(
        sandbox
            .0
            .join("app/src/common/guards/roles_guard.rs")
            .is_file()
    );
}

/// CG12-a: a resource is four files with these texts, registered like a module.
#[test]
fn cg12_a_resource() {
    let sandbox = Sandbox::with_app("cg12-a");
    let run = sandbox.run_in("app", &["generate", "resource", "cats"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        run.stdout,
        "created  src/cats/mod.rs\ncreated  src/cats/cats_module.rs\ncreated  src/cats/cats_controller.rs\n\
         created  src/cats/cats_service.rs\nupdated  src/lib.rs\nupdated  src/app_module.rs\n"
    );
    assert_eq!(
        sandbox.read("app/src/cats/mod.rs"),
        "//! The cats feature. This file lists the files of the folder and exports their types, like an `index.ts`.\n\n\
         pub mod cats_controller;\npub mod cats_module;\npub mod cats_service;\n\n\
         pub use self::cats_controller::CatsController;\npub use self::cats_module::CatsModule;\n\
         pub use self::cats_service::CatsService;\n"
    );
    assert_eq!(
        sandbox.read("app/src/cats/cats_module.rs"),
        "//! Module of the cats feature.\n\nuse pravel::prelude::*;\n\nuse super::CatsController;\nuse super::CatsService;\n\n\
         /// Owns the cats feature.\n#[module(controllers = [CatsController], providers = [CatsService])]\npub struct CatsModule;\n"
    );
    assert_eq!(
        sandbox.read("app/src/cats/cats_controller.rs"),
        "//! HTTP routes of the cats feature.\n\nuse pravel::prelude::*;\n\nuse super::CatsService;\n\n\
         /// Serves `/cats`.\n#[controller(\"cats\")]\nimpl CatsController {\n    \
         fn constructor(cats_service: CatsService);\n\n    /// Answers `GET /cats`.\n    #[get]\n    \
         pub fn find_all() -> String {\n        self.cats_service.find_all()\n    }\n}\n"
    );
    assert_eq!(
        sandbox.read("app/src/cats/cats_service.rs"),
        "//! Business logic of the cats feature.\n\nuse pravel::prelude::*;\n\n\
         /// Business logic of the cats feature.\n#[injectable]\nimpl CatsService {\n    \
         /// Returns the text of the first route.\n    pub fn find_all(&self) -> String {\n        \
         \"This action returns all cats\".to_owned()\n    }\n}\n"
    );
    assert!(sandbox.read("app/src/lib.rs").contains("pub mod cats;"));
    let app_module = sandbox.read("app/src/app_module.rs");
    assert!(
        app_module.contains("use crate::cats::CatsModule;")
            && app_module.contains("imports = [CatsModule]"),
        "{app_module}"
    );
}

/// CG12-b: an existing folder, with or without one of the files of a resource, or `src/<name>.rs`, stops everything.
#[test]
fn cg12_b_a_resource_completes_nothing() {
    for (label, file, named) in [
        ("module", "src/cats/cats_module.rs", "src/cats"),
        ("mod", "src/cats/mod.rs", "src/cats"),
        ("other", "src/cats/notes.rs", "src/cats"),
        ("single", "src/cats.rs", "src/cats.rs"),
        ("empty", "", "src/cats"),
    ] {
        let sandbox = Sandbox::with_app(&format!("cg12-b-{label}"));
        fs::create_dir_all(sandbox.0.join("app/src/cats")).unwrap();
        if !file.is_empty() {
            sandbox.write(&format!("app/{file}"), "// mine\n");
        }
        let before = sandbox.snapshot();
        let run = sandbox.run_in("app", &["g", "res", "cats"]);
        assert_eq!(run.code, 1, "{label}: {}", run.stdout);
        assert_eq!(
            run.stderr,
            format!("error: `{named}` already exists. Nothing was changed\n")
        );
        assert_eq!(sandbox.snapshot(), before, "{label}");
    }
}

/// CG13-a: a second file for a module of a provider or a guard is refused, and so is a second run (CG2).
#[test]
fn cg13_a_two_files_for_one_module() {
    let cases = [
        ("pr", "src/cats/store/mod.rs"),
        ("gu", "src/cats/guards.rs"),
        ("gu", "src/cats/guards/store_guard/mod.rs"),
    ];
    for (index, (kind, file)) in cases.into_iter().enumerate() {
        let sandbox = Sandbox::with_app(&format!("cg13-a-{index}"));
        assert_eq!(sandbox.run_in("app", &["g", "mo", "cats"]).code, 0);
        let path = sandbox.0.join("app").join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "").unwrap();
        let before = sandbox.snapshot();
        let run = sandbox.run_in("app", &["g", kind, "store", "cats"]);
        assert_eq!(run.code, 1, "{file}");
        assert_eq!(
            run.stderr,
            format!("error: `{file}` already exists. Nothing was changed\n")
        );
        assert_eq!(sandbox.snapshot(), before, "{file}");
    }
    let sandbox = Sandbox::with_app("cg13-a-twice");
    assert_eq!(sandbox.run_in("app", &["g", "mo", "cats"]).code, 0);
    for kind in ["pr", "gu"] {
        assert_eq!(sandbox.run_in("app", &["g", kind, "store", "cats"]).code, 0);
        let before = sandbox.snapshot();
        let run = sandbox.run_in("app", &["g", kind, "store", "cats"]);
        assert_eq!(run.code, 1, "{kind}: {}", run.stdout);
        assert!(
            run.stderr.contains("already exists. Nothing was changed"),
            "{}",
            run.stderr
        );
        assert_eq!(sandbox.snapshot(), before, "{kind}");
    }
}

/// CG14-a: a class that a file of the registration declares or imports from elsewhere is not generated.
#[test]
fn cg14_a_clashes_of_the_new_generators() {
    let sandbox = Sandbox::with_app("cg14-a");
    assert_eq!(sandbox.run_in("app", &["g", "mo", "cats"]).code, 0);
    assert_eq!(sandbox.run_in("app", &["g", "gu", "auth", "cats"]).code, 0);
    let module = sandbox.read("app/src/cats/cats_module.rs");
    let mod_rs = sandbox.read("app/src/cats/mod.rs");
    let guards = sandbox.read("app/src/cats/guards/mod.rs");
    let app_module = sandbox.read("app/src/app_module.rs");
    sandbox.write(
        "app/src/cats/cats_module.rs",
        &format!("{module}\npub struct Store;\n"),
    );
    sandbox.write(
        "app/src/cats/mod.rs",
        &format!("{mod_rs}\npub use legacy::Old as Cache;\n"),
    );
    sandbox.write(
        "app/src/cats/guards/mod.rs",
        &format!("{guards}\npub struct RolesGuard;\n"),
    );
    sandbox.write(
        "app/src/app_module.rs",
        &after_doc(&app_module, "use crate::legacy::DogsModule;"),
    );
    let before = sandbox.snapshot();
    let cases: [(&[&str], &str); 5] = [
        (
            &["g", "pr", "store", "cats"],
            "`src/cats/cats_module.rs` declares `Store` already",
        ),
        (
            &["g", "pr", "cache", "cats"],
            "`src/cats/mod.rs` imports `Cache` from another path already",
        ),
        (
            &["g", "gu", "roles", "cats"],
            "`src/cats/guards/mod.rs` declares `RolesGuard` already",
        ),
        (
            &["g", "res", "dogs"],
            "`src/app_module.rs` imports `DogsModule` from another path already",
        ),
        (
            &["g", "res", "app"],
            "`src/app_module.rs` declares `AppModule` already",
        ),
    ];
    for (args, message) in cases {
        let run = sandbox.run_in("app", args);
        assert_eq!(run.code, 1, "{args:?}: {}", run.stdout);
        assert!(
            run.stderr.starts_with(&format!("error: {message}")),
            "{}",
            run.stderr
        );
        assert_eq!(sandbox.snapshot(), before, "{args:?}");
    }
}

/// Runs `args` in the application and checks that the command is refused with `message` and changes nothing.
fn refused(sandbox: &Sandbox, args: &[&str], message: &str) {
    let before = sandbox.snapshot();
    let run = sandbox.run_in("app", args);
    assert_eq!(run.code, 1, "{args:?}: {}", run.stdout);
    assert_eq!(run.stderr, format!("error: {message}\n"), "{args:?}");
    assert_eq!(run.stdout, "", "{args:?}");
    assert_eq!(sandbox.snapshot(), before, "{args:?}");
}

/// CG18-a: a provider named like its feature, and a guard of a feature named `guards`, would be a module inside a
/// module of the same name, which `pravel lint` refuses.
#[test]
fn cg18_a_a_name_like_the_folder_is_refused() {
    let sandbox = Sandbox::with_app("cg18-a");
    assert_eq!(sandbox.run_in("app", &["g", "mo", "big-cats"]).code, 0);
    refused(
        &sandbox,
        &["g", "pr", "BigCats", "big_cats"],
        "`BigCats` is the name of the feature itself. Choose another name, such as `big-cats-repository`",
    );
    assert_eq!(sandbox.run_in("app", &["g", "mo", "guards"]).code, 0);
    refused(
        &sandbox,
        &["g", "gu", "roles", "guards"],
        "`src/guards/guards` would be a module inside one of its own name, which clippy refuses. Nothing was changed. \
         Choose another feature, such as `common`",
    );
}

/// CG19-a: an entry of the list that has the name of the new class but is not that class is refused, also when it has
/// generics.
#[test]
fn cg19_a_an_entry_in_the_way_is_refused() {
    let sandbox = Sandbox::with_app("cg19-a");
    assert_eq!(sandbox.run_in("app", &["g", "mo", "cats"]).code, 0);
    let module = sandbox.read("app/src/cats/cats_module.rs");
    let app_module = sandbox.read("app/src/app_module.rs");
    let message = |file: &str, entry: &str, key: &str, what: &str| {
        format!(
            "`{file}` lists `{entry}` in `{key}` already, so the new {what} would not be the one registered. \
             Nothing was changed. Choose another name, or remove that entry"
        )
    };
    for (name, entry) in [
        ("store", "crate::shared::Store"),
        ("repository", "pravel_orm::Repository<cat::Entity>"),
        ("repository", "Repository<cat::Entity>"),
        ("store", "super::other::Store"),
        ("store", "super::store::Store"),
        ("store", "crate::cats::store::Store"),
    ] {
        sandbox.write(
            "app/src/cats/cats_module.rs",
            &module.replace("#[module()]", &format!("#[module(providers = [{entry}])]")),
        );
        refused(
            &sandbox,
            &["g", "pr", name, "cats"],
            &message("src/cats/cats_module.rs", entry, "providers", "provider"),
        );
    }
    sandbox.write(
        "app/src/cats/cats_module.rs",
        &module.replace(
            "#[module()]",
            "#[module(controllers = [other::CatsController], providers = [other::CatsService])]",
        ),
    );
    for (kind, what, key) in [
        ("co", "controller", "controllers"),
        ("s", "service", "providers"),
    ] {
        let class = if kind == "co" {
            "CatsController"
        } else {
            "CatsService"
        };
        refused(
            &sandbox,
            &["g", kind, "cats"],
            &message(
                "src/cats/cats_module.rs",
                &format!("other::{class}"),
                key,
                what,
            ),
        );
    }
    sandbox.write(
        "app/src/app_module.rs",
        &app_module.replace("imports = [CatsModule]", "imports = [legacy::DogsModule]"),
    );
    for (kind, what) in [("mo", "module"), ("res", "resource")] {
        refused(
            &sandbox,
            &["g", kind, "dogs"],
            &message("src/app_module.rs", "legacy::DogsModule", "imports", what),
        );
    }
}

/// CG19-b: the plain name and the paths that the command could import count as listed, so nothing is listed twice.
#[test]
fn cg19_b_the_path_of_the_new_class_counts_as_listed() {
    for (index, entry) in ["Store", "self::Store", "super::Store", "crate::cats::Store"]
        .into_iter()
        .enumerate()
    {
        let sandbox = Sandbox::with_app(&format!("cg19-b-{index}"));
        assert_eq!(sandbox.run_in("app", &["g", "mo", "cats"]).code, 0);
        let module = sandbox
            .read("app/src/cats/cats_module.rs")
            .replace("#[module()]", &format!("#[module(providers = [{entry}])]"));
        sandbox.write("app/src/cats/cats_module.rs", &module);
        let run = sandbox.run_in("app", &["g", "pr", "store", "cats"]);
        assert_eq!(run.code, 0, "{entry}: {}", run.stderr);
        let after = sandbox.read("app/src/cats/cats_module.rs");
        assert!(
            after.contains(&format!("#[module(providers = [{entry}])]")),
            "{after}"
        );
    }
}

/// CG20-a: a `mod guards` that does not stand for the folder, or another item of that name, is refused.
#[test]
fn cg20_a_another_mod_guards_is_refused() {
    let sandbox = Sandbox::with_app("cg20-a");
    assert_eq!(sandbox.run_in("app", &["g", "mo", "cats"]).code, 0);
    let mod_rs = sandbox.read("app/src/cats/mod.rs");
    let hidden = "so the new guard would not be the module that is compiled. Nothing was changed. \
                  Write `mod guards;` there instead, or remove that declaration";
    let clash = "`src/cats/mod.rs` has another item named `guards`, so `mod guards` would clash with it. \
                 Nothing was changed. Rename or remove that item";
    for (line, message) in [
        (
            "mod guards {}",
            format!("`src/cats/mod.rs` declares `mod guards` with a body, {hidden}"),
        ),
        (
            "#[path = \"other.rs\"]\nmod guards;",
            format!("`src/cats/mod.rs` declares `mod guards` with `#[path]`, {hidden}"),
        ),
        (
            "#[cfg(unix)]\npub mod guards;",
            format!("`src/cats/mod.rs` declares `mod guards` with `#[cfg]`, {hidden}"),
        ),
        ("pub use crate::common::guards;", clash.to_owned()),
        ("use crate::common::roles as guards;", clash.to_owned()),
        ("use crate::common::guards::{self};", clash.to_owned()),
        (
            "#[allow(non_camel_case_types)]\nstruct guards;",
            clash.to_owned(),
        ),
        ("type guards = u8;", clash.to_owned()),
    ] {
        sandbox.write("app/src/cats/mod.rs", &format!("{mod_rs}\n{line}\n"));
        refused(&sandbox, &["g", "gu", "roles", "cats"], &message);
    }
}

/// CG20-b: the same for the module of a provider in `mod.rs`, and of a guard in `guards/mod.rs`.
#[test]
fn cg20_b_another_mod_of_the_new_file_is_refused() {
    let sandbox = Sandbox::with_app("cg20-b");
    assert_eq!(sandbox.run_in("app", &["g", "mo", "cats"]).code, 0);
    assert_eq!(sandbox.run_in("app", &["g", "gu", "auth", "cats"]).code, 0);
    let mod_rs = sandbox.read("app/src/cats/mod.rs");
    let guards = sandbox.read("app/src/cats/guards/mod.rs");
    sandbox.write(
        "app/src/cats/mod.rs",
        &format!("{mod_rs}\nmod store {{}}\n"),
    );
    refused(
        &sandbox,
        &["g", "pr", "store", "cats"],
        "`src/cats/mod.rs` declares `mod store` with a body, so the new provider would not be the module that is \
         compiled. Nothing was changed. Write `mod store;` there instead, or remove that declaration",
    );
    sandbox.write(
        "app/src/cats/guards/mod.rs",
        &format!("{guards}\nmod roles_guard {{}}\n"),
    );
    refused(
        &sandbox,
        &["g", "gu", "roles", "cats"],
        "`src/cats/guards/mod.rs` declares `mod roles_guard` with a body, so the new guard would not be the module \
         that is compiled. Nothing was changed. Write `mod roles_guard;` there instead, or remove that declaration",
    );
}

/// CG19-c: an entry written as a `super::` or `crate::` path needs no `use`, which would be unused. A plain name and a
/// `self::` path name what is in scope, so they get the `use` that is missing.
#[test]
fn cg19_c_no_use_beside_a_path() {
    for (index, (entry, wants_use)) in [
        ("Store", true),
        ("self::Store", true),
        ("super::Store", false),
        ("crate::cats::Store", false),
        ("Store, crate::cats::Store", true),
    ]
    .into_iter()
    .enumerate()
    {
        let sandbox = Sandbox::with_app(&format!("cg19-c-{index}"));
        assert_eq!(sandbox.run_in("app", &["g", "mo", "cats"]).code, 0);
        let module = sandbox
            .read("app/src/cats/cats_module.rs")
            .replace("#[module()]", &format!("#[module(providers = [{entry}])]"));
        sandbox.write("app/src/cats/cats_module.rs", &module);
        let run = sandbox.run_in("app", &["g", "pr", "store", "cats"]);
        assert_eq!(run.code, 0, "{entry}: {}", run.stderr);
        let after = sandbox.read("app/src/cats/cats_module.rs");
        assert_eq!(
            after.contains("use super::Store;\n"),
            wants_use,
            "{entry}: {after}"
        );
        assert_eq!(after != module, wants_use, "{entry}: {after}");
    }
}

/// CG19-d: the same for `generate module` and the path that it would import.
#[test]
fn cg19_d_no_use_beside_the_path_of_a_module() {
    let sandbox = Sandbox::with_app("cg19-c-module");
    let app_module = sandbox.read("app/src/app_module.rs").replace(
        "providers = [AppService]",
        "providers = [AppService], imports = [crate::cats::CatsModule]",
    );
    sandbox.write("app/src/app_module.rs", &app_module);
    let run = sandbox.run_in("app", &["g", "mo", "cats"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(sandbox.read("app/src/app_module.rs"), app_module);
}
