//! Runs `pravel migration:*` and `pravel query` on projects made by hand, with a stand-in for Cargo, and, on request,
//! against an application that is built. The stand-in is a small program compiled with `rustc`, so it works on every
//! system: `metadata` goes to the real Cargo, and everything else is noted and answered as the test chooses.

// Clippy allows `unwrap` in test functions only, not in the helpers they share.
#![allow(clippy::unwrap_used)]

mod common;

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::OnceLock,
};

use common::{extensions, patch_pravel};
use serde_json::{Value, json};

/// The stand-in for Cargo. `metadata` is the real one. Anything else notes its arguments, a line each, and its standard
/// input, prints the file `answer` and ends with the code in the file `code`.
const STAND_IN: &str = r#"
use std::io::{Read, Write};

/// Does what the module says.
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|first| first == "metadata") {
        let status = std::process::Command::new(std::env::var_os("REAL_CARGO").unwrap())
            .args(&args)
            .status()
            .unwrap();
        std::process::exit(status.code().unwrap_or(1));
    }
    let dir = std::path::PathBuf::from(std::env::var_os("FAKE_DIR").unwrap());
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input).unwrap();
    std::fs::write(dir.join("stdin"), input).unwrap();
    std::fs::write(dir.join("args"), args.join("\n")).unwrap();
    let answer = std::fs::read(dir.join("answer")).unwrap_or_default();
    std::io::stdout().write_all(&answer).unwrap();
    let code = std::fs::read_to_string(dir.join("code")).unwrap_or_default();
    std::process::exit(code.trim().parse().unwrap_or(0));
}
"#;

/// Compiles the stand-in once and returns it.
fn stand_in() -> &'static Path {
    static PROGRAM: OnceLock<PathBuf> = OnceLock::new();
    PROGRAM.get_or_init(|| {
        let dir =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("orm-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let source = dir.join("cargo.rs");
        fs::write(&source, STAND_IN).unwrap();
        let program = dir.join(format!("cargo{}", std::env::consts::EXE_SUFFIX));
        let rustc = std::env::var_os("RUSTC").unwrap_or_else(|| "rustc".into());
        let status = Command::new(rustc)
            .arg("--edition=2024")
            .arg(&source)
            .arg("-o")
            .arg(&program)
            .status()
            .unwrap();
        assert!(status.success());
        program
    })
}

/// What a run of `pravel` printed and how it ended.
struct Run {
    /// The exit code.
    code: i32,
    /// Standard output.
    stdout: String,
    /// Standard error.
    stderr: String,
}

impl Run {
    /// The only line of standard output, as JSON.
    fn json(&self) -> Value {
        assert_eq!(
            self.stdout.lines().count(),
            1,
            "{}{}",
            self.stdout,
            self.stderr
        );
        serde_json::from_str(&self.stdout).unwrap()
    }
}

/// The dependencies of a project that has what the commands need.
const COMPLETE: &str =
    "[dependencies]\npravel-orm = { version = \"0.1\", features = [\"sqlite\", \"migrations\"] }\n";

/// A database `MainDb` whose options name no migrations.
const MAIN_DB: &str = "//! Database.\n\n/// Names it.\npub struct MainDb;\n\nimpl ModuleOptions for MainDb {\n    \
    type Options = OrmOptions;\n    type Imports = ();\n\n    /// Reads nothing.\n    async fn create((): ()) -> \
    Result<OrmOptions> {\n        Ok(OrmOptions::new(\"sqlite:app.db\"))\n    }\n}\n";

/// A `Migrator` with an empty list.
const MIGRATOR: &str = "//! Migrations.\n\nuse pravel_orm::migrations::*;\n\n/// Lists them.\npub struct Migrator;\n\n\
    #[async_trait::async_trait]\nimpl MigratorTrait for Migrator {\n    /// All of them.\n    fn migrations() -> \
    Vec<Box<dyn MigrationTrait>> {\n        vec![]\n    }\n}\n";

/// The tool for one database, as it is written.
const TOOL: &str = "//! The tool behind `pravel migration:run` and the other commands for the database.\n\n\
    use shop::database::MainDb;\n\n/// Runs the command in the arguments. Add a line `.database::<Other>()` for \
    another database.\n#[pravel::main]\nasync fn main() -> std::process::ExitCode {\n    \
    pravel_orm::cli::Cli::new().database::<MainDb>().run().await\n}\n";

/// A folder of the temporary folder with the package `shop`, removed when the test ends.
struct Project(PathBuf);

impl Project {
    /// Writes a package `shop` with these dependency tables, a library and nothing in it.
    fn new(test: &str, dependencies: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("pravel-orm-{}-{test}", std::process::id()));
        fs::remove_dir_all(&dir).ok();
        let project = Self(dir);
        let package = "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        project.write("shop/Cargo.toml", &format!("{package}{dependencies}"));
        project.write("shop/src/lib.rs", "//! App.\n");
        project
    }

    /// The same, with the database `MainDb`.
    fn with_database(test: &str) -> Self {
        let project = Self::new(test, COMPLETE);
        project.write("shop/src/lib.rs", "//! App.\n\npub mod database;\n");
        project.write("shop/src/database.rs", MAIN_DB);
        project
    }

    /// Writes a file below the folder.
    fn write(&self, file: &str, text: &str) {
        let path = self.0.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// Reads a file below the folder, with `\n` as the end of its lines.
    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.0.join(file))
            .unwrap()
            .replace("\r\n", "\n")
    }

    /// Every file of the package with its content.
    fn snapshot(&self) -> Vec<(PathBuf, Vec<u8>)> {
        let mut found = Vec::new();
        let mut folders = vec![self.0.join("shop")];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                match path.is_dir() {
                    true => folders.push(path),
                    false => found.push((path.clone(), fs::read(path).unwrap())),
                }
            }
        }
        found.sort();
        found
    }

    /// Runs `pravel` in the package with the stand-in as Cargo and `input` as its standard input.
    fn run_with(&self, args: &[&str], input: &[u8]) -> Run {
        for file in ["args", "stdin"] {
            fs::remove_file(self.0.join(file)).ok();
        }
        let mut child = Command::new(env!("CARGO_BIN_EXE_pravel"))
            .args(args)
            .current_dir(self.0.join("shop"))
            .env("CARGO", stand_in())
            .env("REAL_CARGO", env!("CARGO"))
            .env("FAKE_DIR", &self.0)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(input).unwrap();
        let output = child.wait_with_output().unwrap();
        Run {
            code: output.status.code().unwrap(),
            stdout: String::from_utf8(output.stdout).unwrap(),
            stderr: String::from_utf8(output.stderr).unwrap(),
        }
    }

    /// Runs `pravel` without input.
    fn run(&self, args: &[&str]) -> Run {
        self.run_with(args, b"")
    }

    /// The arguments that the tool was started with, if it was.
    fn started(&self) -> Option<Vec<String>> {
        let args = fs::read_to_string(self.0.join("args")).ok()?;
        Some(args.lines().map(str::to_owned).collect())
    }

    /// Runs `pravel`, expects the exit code and that nothing was written or built. Returns the standard error.
    fn refused(&self, args: &[&str], code: i32) -> String {
        let before = self.snapshot();
        let run = self.run(args);
        assert_eq!(run.code, code, "{args:?}: {}{}", run.stdout, run.stderr);
        assert_eq!(self.snapshot(), before, "{args:?}");
        assert_eq!(self.started(), None, "{args:?}");
        run.stderr
    }

    /// The name of the only file of `folder` that ends in `end`.
    fn only(&self, folder: &str, end: &str) -> String {
        let found: Vec<String> = fs::read_dir(self.0.join(folder))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name.ends_with(end))
            .collect();
        assert_eq!(found.len(), 1, "{found:?}");
        found.concat()
    }

    /// Fails when `rustfmt` would change a file of the package.
    fn assert_formatted(&self, files: &[&str]) {
        let status = Command::new("rustfmt")
            .args(["--check", "--edition=2024"])
            .args(files.iter().map(|file| self.0.join("shop").join(file)))
            .status()
            .unwrap();
        assert!(status.success(), "{files:?}");
    }
}

impl Drop for Project {
    /// Removes the folder.
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

/// What is misspelt, also the command itself, stops before anything is read or built.
#[test]
fn a_misspelt_command_builds_nothing() {
    let project = Project::with_database("misspelt");
    let error = project.refused(&["migration", "run"], 2);
    assert!(
        error.contains("unknown command `migration`. Did you mean `migration:run`?"),
        "{error}"
    );
    for args in [
        &["migration:rn"][..],
        &["migration:run", "--databse", "MainDb"],
        &["migration:show", "extra"],
        &["query", "SELECT 1", "--limit", "none"],
        &["query"],
        &["migration:create"],
    ] {
        project.refused(args, 2);
    }
    let run = project.run(&["migration:run", "--jsn", "--json"]);
    assert_eq!(run.code, 2);
    assert_eq!(run.json(), json!({"error": "unknown option `--jsn`"}));
    for command in ["migration:create", "migration:run", "query"] {
        let run = project.run(&[command, "--help"]);
        assert_eq!(run.code, 0);
        assert!(run.stdout.starts_with("Usage: pravel "), "{}", run.stdout);
    }
}

/// CO1 and CO7: each missing part is refused with what to do, and no file changes.
#[test]
fn co1_each_missing_part() {
    let project = Project::new("missing", "");
    let error = project.refused(&["migration:run"], 1);
    assert!(
        error.contains("pravel add pravel-orm -F pravel-orm/sqlite,pravel-orm/migrations"),
        "{error}"
    );
    let other = COMPLETE.replace("\"sqlite\", \"migrations\"", "\"postgres\"");
    let project = Project::new("feature", &other);
    let error = project.refused(&["query", "SELECT 1"], 1);
    assert!(error.contains("-F pravel-orm/migrations"), "{error}");

    let project = Project::new("nothing", COMPLETE);
    let error = project.refused(&["migration:show"], 1);
    assert!(error.contains("declares no database"), "{error}");
    let error = project.refused(&["migration:show", "--database", "MainDb"], 2);
    assert!(error.contains("`MainDb` is no database"), "{error}");
    fs::remove_file(project.0.join("shop/src/lib.rs")).unwrap();
    project.write("shop/src/main.rs", "fn main() {}\n");
    let error = project.refused(&["migration:create", "a"], 1);
    assert!(error.contains("need a library"), "{error}");

    let project = Project::with_database("two");
    let two = format!(
        "{MAIN_DB}{}",
        MAIN_DB
            .replace("MainDb", "Logs")
            .replace("//! Database.\n", "")
    );
    project.write("shop/src/database.rs", &two);
    for command in [&["migration:run"][..], &["migration:create", "a"]] {
        let error = project.refused(command, 2);
        assert!(error.contains("several databases: Logs, MainDb"), "{error}");
    }
    let run = project.run(&["migration:run", "--database=Nope", "--json"]);
    assert_eq!(run.code, 2);
    assert!(
        run.json()["error"]
            .as_str()
            .unwrap()
            .contains("Logs, MainDb")
    );

    // The tool that is written has both, and the one that was named is passed on.
    let run = project.run(&["migration:run", "--database", "Logs"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(project.started().unwrap().last().unwrap(), "Logs");
    let tool = project.read("shop/examples/orm.rs");
    assert!(
        tool.contains("use shop::database::Logs;\nuse shop::database::MainDb;\n"),
        "{tool}"
    );
    assert!(
        tool.contains(
            "    pravel_orm::cli::Cli::new()\n        .database::<Logs>()\n        .database::<MainDb>()\n        \
             .run()\n        .await\n}\n"
        ),
        "{tool}"
    );
    project.assert_formatted(&["examples/orm.rs"]);
}

/// CO2: the tool is written once, never changed, and refused when it is something else.
#[test]
fn co2_the_tool() {
    let project = Project::with_database("tool");
    let run = project.run(&["migration:run"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.stderr, "created examples/orm.rs\n");
    assert_eq!(project.read("shop/examples/orm.rs"), TOOL);
    project.assert_formatted(&["examples/orm.rs"]);

    let changed = TOOL.replace("Runs the command", "Does it");
    project.write("shop/examples/orm.rs", &changed);
    let run = project.run(&["migration:run"]);
    assert_eq!((run.code, run.stderr.as_str()), (0, ""));
    assert_eq!(project.read("shop/examples/orm.rs"), changed);

    project.write("shop/examples/orm.rs", "//! Mine.\nfn main() {}\n");
    let error = project.refused(&["migration:run"], 1);
    assert!(error.contains("does not use `pravel_orm::cli`"), "{error}");

    // A tool that is there can know databases that this package does not declare.
    project.write("shop/examples/orm.rs", TOOL);
    project.write("shop/src/lib.rs", "//! App.\n");
    let run = project.run(&["migration:show", "--database", "Other"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(project.started().unwrap().last().unwrap(), "Other");

    let project = Project::with_database("autoexamples");
    let manifest = project.read("shop/Cargo.toml");
    project.write(
        "shop/Cargo.toml",
        &manifest.replace(
            "edition = \"2024\"\n",
            "edition = \"2024\"\nautoexamples = false\n",
        ),
    );
    let run = project.run(&["migration:run"]);
    assert_eq!(run.code, 1);
    assert!(
        run.stderr.contains("[[example]]\nname = \"orm\""),
        "{}",
        run.stderr
    );
    let error = project.refused(&["migration:run"], 1);
    assert!(error.contains("Nothing was changed. Add this"), "{error}");
    let run = project.run(&["migration:create", "a"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stdout.contains("Cargo sees no example `orm`"),
        "{}",
        run.stdout
    );
}

/// CO3: what reaches Cargo, and the exit code of the tool.
#[test]
fn co3_the_arguments_of_cargo() {
    let project = Project::with_database("arguments");
    project.write("code", "1");
    let run = project.run(&[
        "migration:revert",
        "--release",
        "-F",
        "a,b",
        "--features=c",
        "-p",
        "shop",
    ]);
    assert_eq!(run.code, 1);
    let expected = [
        "run",
        "-p",
        "shop",
        "--example",
        "orm",
        "--release",
        "--features",
        "a,b,c",
        "--",
        "migration:revert",
        "--database",
        "MainDb",
    ];
    assert_eq!(project.started().unwrap(), expected);
    project.write("code", "101");
    assert_eq!(project.run(&["migration:run"]).code, 101);
}

/// CO4 and CO15: with `--json` the standard output has the answer only.
#[test]
fn co4_the_answer_of_the_tool() {
    let project = Project::with_database("answer");
    let answer = r#"{"database":"MainDb","kind":"SQLite","migrations":[{"applied":false,"name":"m1"}],"pending":1}"#;
    project.write(
        "answer",
        &format!("starting\n{{\"noise\":1}}\n{answer}\nbye\n"),
    );
    project.write("code", "1");
    let run = project.run(&["migration:show", "--json"]);
    assert_eq!(run.code, 1);
    assert_eq!(run.stdout, format!("{answer}\n"));
    assert!(
        run.stderr.ends_with("starting\n{\"noise\":1}\nbye\n"),
        "{}",
        run.stderr
    );
    assert!(project.started().unwrap().ends_with(&["--json".to_owned()]));

    // An object that the application prints after the answer does not take its place.
    project.write("answer", &format!("{answer}\n{{\"noise\":2}}\n"));
    let run = project.run(&["migration:show", "--json"]);
    assert_eq!(run.stdout, format!("{answer}\n"));

    // A failure of the tool is an answer too.
    project.write("answer", "{\"error\":\"no\"}\n");
    let run = project.run(&["migration:run", "--json"]);
    assert_eq!((run.code, run.json()), (1, json!({"error": "no"})));

    project.write(
        "answer",
        "{\"database\":\"MainDb\",\"kind\":\"SQLite\",\"migrations\":[]}\n",
    );
    project.write("code", "0");
    let run = project.run(&["migration:show", "--json"]);
    assert_eq!(run.code, 1);
    assert_eq!(
        run.json(),
        json!({"error": "the versions of `pravel` and `pravel-orm` differ"})
    );

    project.write("answer", "no JSON\n");
    for (code, expected) in [("0", 1), ("101", 101)] {
        project.write("code", code);
        let run = project.run(&["migration:run", "--json"]);
        assert_eq!(run.code, expected);
        assert!(
            run.json()["error"]
                .as_str()
                .unwrap()
                .contains("gave no answer")
        );
    }
}

/// CO25: the statement reaches the tool as it is written, on its standard input and not in the arguments.
#[test]
fn co25_the_statement() {
    let project = Project::with_database("statement");
    let sql = "SELECT 'é', \"a b\", `c`, '$HOME %PATH%'\nFROM t;";
    let stdin = |project: &Project| fs::read(project.0.join("stdin")).unwrap();
    let run = project.run(&["query", sql]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(stdin(&project), sql.as_bytes());
    let args = project.started().unwrap();
    assert_eq!(args[5..], ["--", "query", "-", "--database", "MainDb"]);

    let run = project.run_with(
        &["query", "-", "--write", "--confirm", "shop", "--limit=7"],
        format!("\u{feff}{sql}").as_bytes(),
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(stdin(&project), sql.as_bytes());
    let args = project.started().unwrap();
    assert_eq!(args[10..], ["--write", "--limit", "7", "--confirm", "shop"]);

    let utf16: Vec<u8> = [0xff, 0xfe]
        .into_iter()
        .chain(sql.encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    fs::write(project.0.join("shop/report.sql"), utf16).unwrap();
    let run = project.run(&["query", "--file", "report.sql"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(stdin(&project), sql.as_bytes());

    project.write("shop/empty.sql", "\n");
    let error = project.refused(&["query", "--file", "empty.sql"], 1);
    assert!(error.contains("empty"), "{error}");
    project.refused(&["query", "--file", "missing.sql"], 1);
    project.refused(&["query", "SELECT 1", "--file", "report.sql"], 2);
}

/// CO7: the command printed as the next step names the database and the package that were given, so that it chooses
/// the same ones.
#[test]
fn co7_the_next_step_keeps_the_options() {
    let project = Project::with_database("next-step");
    project.write("code", "1");
    let run = project.run(&[
        "migration:create",
        "add-stock",
        "--database",
        "MainDb",
        "-p",
        "shop",
    ]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout
            .ends_with("\n  pravel migration:run --database MainDb -p shop\n"),
        "{}",
        run.stdout
    );
}

/// CO9 and CO10: without a `Migrator` it is written, the options name it, and the tool is there. A second migration
/// is added to its list. Nothing is built.
#[test]
fn co9_a_new_migration() {
    let project = Project::with_database("create");
    project.write("code", "1");
    let run = project.run(&["migration:create", "add-stock"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(project.started(), None);
    let first = project.only("shop/src/migrations", "_add_stock.rs");
    let first = first.trim_end_matches(".rs");
    assert_eq!(
        run.stdout,
        format!(
            "created  src/migrations/mod.rs\ncreated  src/migrations/{first}.rs\ncreated  examples/orm.rs\n\
             updated  src/lib.rs\nupdated  src/database.rs\n\nNext steps:\n  write `up` and `down` in \
             src/migrations/{first}.rs\n  pravel migration:run\n"
        )
    );
    assert_eq!(
        project.read("shop/src/lib.rs"),
        "//! App.\n\npub mod database;\npub mod migrations;\n"
    );
    assert_eq!(
        project.read("shop/src/database.rs"),
        MAIN_DB.replace(
            "Ok(OrmOptions::new(\"sqlite:app.db\"))",
            "Ok(OrmOptions::new(\"sqlite:app.db\").migrations::<crate::migrations::Migrator>())"
        )
    );
    assert_eq!(project.read("shop/examples/orm.rs"), TOOL);
    assert_eq!(
        project.read(&format!("shop/src/migrations/{first}.rs")),
        include_str!("expected/empty_migration.rs").replace("\r\n", "\n")
    );
    let migrator = project.read("shop/src/migrations/mod.rs");
    assert!(
        migrator.contains(&format!("vec![Box::new({first}::Migration)]")),
        "{migrator}"
    );
    project.assert_formatted(&["src/lib.rs", "src/database.rs", "examples/orm.rs"]);

    // The next migration needs another second.
    std::thread::sleep(std::time::Duration::from_millis(1100));
    let run = project.run(&["migration:create", "Fill_Prices", "--json"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let second = project.only("shop/src/migrations", "_fill_prices.rs");
    let file = format!("src/migrations/{second}");
    assert_eq!(
        run.json(),
        json!({"database": "MainDb", "file": file, "updated": ["src/migrations/mod.rs"], "notes": []})
    );
    let migrator = project.read("shop/src/migrations/mod.rs");
    let second = second.trim_end_matches(".rs");
    assert!(
        migrator.contains(&format!("pub mod {second};\n")),
        "{migrator}"
    );
    assert!(
        migrator.contains(&format!("Box::new({second}::Migration)")),
        "{migrator}"
    );
    project.assert_formatted(&["src/lib.rs"]);
}

/// CO9: what cannot be edited safely is said, and what is not there is not needed.
#[test]
fn co9_what_is_left_to_the_user() {
    let project = Project::with_database("notes");
    let two = MAIN_DB.replace(
        "Ok(OrmOptions::new(\"sqlite:app.db\"))",
        "Ok(match 1 {\n            1 => OrmOptions::new(\"a\"),\n            _ => OrmOptions::new(\"b\"),\n        })",
    );
    project.write("shop/src/database.rs", &two);
    let run = project.run(&["migration:create", "a"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stdout.contains("more than one `OrmOptions::new(..)`"),
        "{}",
        run.stdout
    );
    assert_eq!(project.read("shop/src/database.rs"), two);
    assert!(
        project
            .read("shop/src/lib.rs")
            .contains("pub mod migrations;")
    );

    // A list that is no `vec![..]`.
    let project = Project::with_database("list");
    let migrator = MIGRATOR.replace("vec![]", "Vec::new()");
    project.write(
        "shop/src/lib.rs",
        "//! App.\n\npub mod database;\npub mod migrations;\n",
    );
    project.write("shop/src/migrations.rs", &migrator);
    let run = project.run(&["migration:create", "a"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stdout.contains("not changed: src/migrations.rs"),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout
            .contains("nothing runs the migrations of `MainDb` yet"),
        "{}",
        run.stdout
    );
    assert_eq!(project.read("shop/src/migrations.rs"), migrator);
    project.only("shop/src/migrations", "_a.rs");

    // Without a database: the migration and the `Migrator`, and no tool.
    let project = Project::new("alone", COMPLETE);
    let run = project.run(&["migration:create", "a"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stdout
            .contains("add `.migrations::<crate::migrations::Migrator>()`"),
        "{}",
        run.stdout
    );
    assert!(!project.0.join("shop/examples").exists());

    // The database in the crate root, which is edited once.
    let project = Project::new("root", COMPLETE);
    project.write("shop/src/lib.rs", MAIN_DB);
    let run = project.run(&["migration:create", "a"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let root = project.read("shop/src/lib.rs");
    assert!(root.contains("pub mod migrations;"), "{root}");
    assert!(
        root.contains(".migrations::<crate::migrations::Migrator>()"),
        "{root}"
    );
}

/// Two migrations of one second would have no order, so the second is refused.
#[test]
fn co9_a_second_migration_of_the_same_second() {
    let project = Project::with_database("second");
    // The clock can move between two runs, so a few pairs are tried.
    let is_refused = (0..10).any(|at| {
        let first = project.run(&["migration:create", &format!("a{at}")]);
        // The pair before may have ended in this second too.
        if first.code != 0 {
            return true;
        }
        let before = project.snapshot();
        let run = project.run(&["migration:create", &format!("b{at}")]);
        if run.code == 0 {
            return false;
        }
        assert!(run.stderr.contains("this very second"), "{}", run.stderr);
        assert_eq!(project.snapshot(), before);
        true
    });
    assert!(is_refused);
}

/// Two markers of one name, a private one and a database that the library does not declare, with a tool that is there.
#[test]
fn co7_names_that_the_tool_cannot_tell_apart() {
    let project = Project::new("same-name", COMPLETE);
    let db = MAIN_DB.replace("MainDb", "Db");
    project.write(
        "shop/src/lib.rs",
        "//! App.\n\npub mod audit;\npub mod shop;\n",
    );
    project.write("shop/src/shop.rs", &db);
    project.write("shop/src/audit.rs", &db);
    let tool = TOOL
        .replace("database::MainDb", "shop::Db")
        .replace("MainDb", "Db");
    project.write("shop/examples/orm.rs", &tool);
    for wanted in ["crate::audit::Db", "crate::shop::Db", "Db"] {
        let error = project.refused(&["migration:revert", "--database", wanted], 2);
        assert!(
            error.contains("two databases are named `Db`: rename one"),
            "{error}"
        );
    }
    // A private one counts too.
    project.write("shop/src/lib.rs", "//! App.\n\nmod audit;\npub mod shop;\n");
    let error = project.refused(&["migration:revert", "--database", "crate::shop::Db"], 2);
    assert!(error.contains("rename one"), "{error}");
    project.write("shop/src/audit.rs", &db.replace("Db", "Audit"));
    let error = project.refused(&["migration:run", "--database", "Audit"], 1);
    assert!(
        error.contains("`crate::audit::Audit` is not `pub`"),
        "{error}"
    );
    // One that the library does not declare is for the tool to know.
    let run = project.run(&["migration:run", "--database", "Other"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(project.started().unwrap().last().unwrap(), "Other");
}

/// A URL where a name belongs is not repeated, and nothing is built.
#[test]
fn a_database_that_is_no_name() {
    let project = Project::with_database("url");
    for args in [
        &["migration:run", "--database", "postgres://u:secret@h/shop"][..],
        &[
            "query",
            "SELECT 1",
            "--database=postgres://u:secret@h/shop",
            "--json",
        ],
    ] {
        let run = project.run(args);
        assert_eq!(run.code, 2);
        let said = format!("{}{}", run.stdout, run.stderr);
        assert!(!said.contains("secret"), "{said}");
        assert_eq!(project.started(), None);
    }
}

/// What a `#[cfg]` can leave out and what `migrations_run` does.
#[test]
fn co9_what_is_noted() {
    let project = Project::with_database("cfg");
    let logs = MAIN_DB
        .replace("MainDb", "Logs")
        .replace("//! Database.\n", "");
    project.write(
        "shop/src/lib.rs",
        "//! App.\n\npub mod database;\n#[cfg(unix)]\npub mod logs;\n",
    );
    project.write("shop/src/logs.rs", &logs);
    let run = project.run(&["migration:run", "--database", "MainDb"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stderr
            .contains("`crate::logs::Logs` is under `#[cfg(..)]`"),
        "{}",
        run.stderr
    );
    assert_eq!(project.read("shop/examples/orm.rs"), TOOL);

    let project = Project::with_database("function");
    let with_function = MAIN_DB.replace("\"sqlite:app.db\"))", "\"a\").migrations_run(seed))");
    project.write("shop/src/database.rs", &with_function);
    let run = project.run(&["migration:create", "a"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    let database = project.read("shop/src/database.rs");
    assert!(
        database.contains(".migrator::<crate::migrations::Migrator>()"),
        "{database}"
    );
}

/// A file outside the package is not changed, and with `-p` the paths start where the user stands.
#[test]
fn co9_outside_the_package_and_from_the_workspace() {
    let project = Project::new("outside", COMPLETE);
    project.write(
        "shop/src/lib.rs",
        "//! App.\n\n#[path = \"../../database.rs\"]\npub mod database;\n",
    );
    project.write("database.rs", MAIN_DB);
    let run = project.run(&["migration:create", "a"]);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stdout.contains("outside this package"),
        "{}",
        run.stdout
    );
    assert_eq!(project.read("database.rs"), MAIN_DB);

    let project = Project::with_database("package");
    project.write(
        "Cargo.toml",
        "[workspace]\nmembers = [\"shop\"]\nresolver = \"3\"\n",
    );
    let output = Command::new(env!("CARGO_BIN_EXE_pravel"))
        .args(["migration:create", "a", "-p", "shop", "--json"])
        .current_dir(&project.0)
        .env("CARGO", env!("CARGO"))
        .output()
        .unwrap();
    let answer: Value = serde_json::from_slice(&output.stdout).unwrap();
    let file = answer["file"].as_str().unwrap();
    assert!(file.starts_with("shop/src/migrations/m"), "{answer}");
    assert!(project.0.join(file).is_file(), "{answer}");
}

/// The whole way on an application that is built: the commands run the tool that the CLI writes, against the
/// `pravel-orm` of the folder of the extensions.
#[test]
#[ignore = "builds a whole application and needs the extensions next to this repository"]
fn a_whole_way_with_the_database() {
    let project = Project::new("whole", "");
    fs::remove_dir_all(&project.0).unwrap();
    fs::create_dir_all(&project.0).unwrap();
    let app = project.0.join("shop");
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("resource");
    let run = |dir: &Path, program: &str, args: &[&str]| {
        let output = Command::new(program)
            .args(args)
            .current_dir(dir)
            .env("CARGO", env!("CARGO"))
            .env("CARGO_TARGET_DIR", &target)
            .env_remove("DATABASE_URL")
            .output()
            .unwrap();
        let stdout = String::from_utf8(output.stdout).unwrap();
        let stderr = String::from_utf8(output.stderr).unwrap();
        println!("{args:?}: {stdout}{stderr}");
        (output.status.code().unwrap(), stdout)
    };
    let pravel = env!("CARGO_BIN_EXE_pravel");
    let succeeds = |dir: &Path, args: &[&str]| {
        let (code, stdout) = run(dir, pravel, args);
        assert_eq!(code, 0, "{args:?}");
        stdout
    };
    succeeds(&project.0, &["new", "shop"]);
    patch_pravel(&app);
    for (name, features) in [
        ("pravel-orm", "sqlite,migrations"),
        ("pravel-validation", ""),
    ] {
        let folder = extensions().join(name.trim_start_matches("pravel-"));
        let mut args = vec!["add", name, "--path", folder.to_str().unwrap()];
        if !features.is_empty() {
            args.extend(["-F", features]);
        }
        succeeds(&app, &args);
    }
    succeeds(&app, &["add", "serde", "-F", "derive"]);
    succeeds(&app, &["add", "-D", "serde_json"]);
    succeeds(
        &app,
        &[
            "generate",
            "resource",
            "products",
            "name:string:unique",
            "price:i64",
        ],
    );

    let json = |args: &[&str]| -> (i32, Value) {
        let (code, stdout) = run(&app, pravel, args);
        assert_eq!(stdout.lines().count(), 1, "{stdout}");
        (code, serde_json::from_str(&stdout).unwrap())
    };
    succeeds(&app, &["migration:run"]);
    let (code, shown) = json(&["migration:show", "--json"]);
    assert_eq!((code, &shown["pending"]), (0, &json!(0)));
    succeeds(&app, &["migration:create", "add-stock"]);
    let (code, shown) = json(&["migration:show", "--json"]);
    assert_eq!((code, &shown["pending"]), (1, &json!(1)));
    let (code, ran) = json(&["migration:run", "--json"]);
    assert_eq!((code, ran["migrations"].as_array().unwrap().len()), (0, 1));
    succeeds(&app, &["migration:revert"]);
    succeeds(
        &app,
        &[
            "query",
            "INSERT INTO products (name, price) VALUES ('é $x', 7)",
            "--write",
        ],
    );
    let (code, answer) = json(&["query", "SELECT name, price FROM products", "--json"]);
    assert_eq!(
        (code, &answer["rows"]),
        (0, &json!([["é $x", 7]])),
        "{answer}"
    );
    let (code, refused) = json(&["query", "DELETE FROM products", "--json"]);
    assert_eq!(code, 1, "{refused}");
    let (code, _) = run(&app, env!("CARGO"), &["fmt", "--check"]);
    assert_eq!(code, 0);
    succeeds(&app, &["lint"]);
    succeeds(&app, &["test"]);

    // CO16 and CO19: the entities fit, one changes, and the migration that is generated closes the difference.
    succeeds(&app, &["migration:run"]);
    let (code, checked) = json(&["migration:generate", "--check", "--json"]);
    assert_eq!((code, &checked["up"]), (0, &json!([])), "{checked}");
    let entity = app.join("src/products/product_entity.rs");
    let text = fs::read_to_string(&entity).unwrap();
    let changed = text.replacen(
        "pub name: String,",
        "pub name: String,\n    pub note: Option<String>,",
        1,
    );
    assert_ne!(changed, text);
    fs::write(&entity, changed).unwrap();
    let (code, checked) = json(&["migration:generate", "--check", "--json"]);
    assert_eq!(code, 1, "{checked}");
    let (code, written) = json(&["migration:generate", "add-note", "--json"]);
    assert_eq!(code, 0, "{written}");
    assert!(
        app.join(written["file"].as_str().unwrap()).is_file(),
        "{written}"
    );
    succeeds(&app, &["migration:run"]);
    let (code, checked) = json(&["migration:generate", "--check", "--json"]);
    assert_eq!((code, &checked["up"]), (0, &json!([])), "{checked}");
    succeeds(&app, &["migration:revert"]);
    succeeds(&app, &["migration:run"]);
    let (code, log) = json(&["schema:log", "--json"]);
    assert_eq!((code, &log["sync"]), (0, &json!([])), "{log}");
    let (code, listed) = json(&["schema:drop", "--json"]);
    assert_eq!((code, &listed["dropped"]), (1, &json!(false)), "{listed}");
    let (code, _) = run(&app, env!("CARGO"), &["fmt", "--check"]);
    assert_eq!(code, 0);
}

/// Section 4: what the commands of part 2 do not take stops before anything is built, and no URL is repeated.
#[test]
fn co19_arguments_of_part_2() {
    let project = Project::with_database("part2-arguments");
    for args in [
        &["migration:generate"][..],
        &["migration:generate", "a", "--check"],
        &["migration:create", "a", "--check"],
        &["schema:log", "extra"],
        &["schema:log", "--confirm", "app"],
        &["schema:drop", "--allow-drops"],
        &["schema:drop", "--beside-migrations"],
        &["schema:sync", "--check"],
    ] {
        project.refused(args, 2);
    }
    let url = "postgres://me:secret@host/app";
    let error = project.refused(&["schema:drop", "--confirm", url], 2);
    assert!(!error.contains("secret"), "{error}");
    for command in ["migration:generate", "schema:sync"] {
        let run = project.run(&[command, "--help"]);
        assert_eq!(run.code, 0);
        assert!(run.stdout.starts_with("Usage: pravel "), "{}", run.stdout);
    }
}

/// CO19 and CO20: the whole migration from the answer of the tool, and nothing written when there is nothing to add.
#[test]
fn co19_a_generated_migration() {
    let project = Project::with_database("generate");
    let answer = |up: &[&str], left_out: Value| {
        let down: &[&str] = if up.is_empty() {
            &[]
        } else {
            &["DROP TABLE \"a\""]
        };
        let notes: &[&str] = if up.is_empty() {
            &[]
        } else {
            &["`down` deletes the data"]
        };
        json!({
            "database": "MainDb", "kind": "SQLite", "up": up, "down": down, "left_out": left_out,
            "notes": notes,
        })
        .to_string()
    };
    project.write("answer", &answer(&[], json!([])));
    let run = project.run(&["migration:generate", "add-a"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert_eq!(
        run.stdout,
        "compared with MainDb: SQLite\nthe tables fit the entities: no migration was written\n"
    );
    assert_eq!(
        project.started().unwrap()[5..],
        ["--", "migration:generate", "--database", "MainDb", "--json"]
    );
    assert!(!project.0.join("shop/src/migrations").exists());

    project.write(
        "answer",
        &answer(
            &[],
            json!([{"table": "old", "name": null, "reason": "no entity"}]),
        ),
    );
    let run = project.run(&["migration:generate", "add-a"]);
    assert_eq!(
        run.stdout,
        "compared with MainDb: SQLite\nleft out: old: no entity\nthe tables fit the entities\n"
    );

    let left = json!([{"table": "a", "name": "b", "reason": "another type"}]);
    project.write("answer", &answer(&[], left.clone()));
    project.write("code", "1");
    let run = project.run(&["migration:generate", "add-a", "--json"]);
    assert_eq!(run.code, 1);
    assert_eq!(run.json()["file"], Value::Null);
    assert!(!project.0.join("shop/src/migrations").exists());

    project.write("answer", &answer(&["CREATE TABLE \"a\" (\"#\" int)"], left));
    project.write("code", "0");
    let run = project.run(&["migration:generate", "add-a", "--database", "MainDb"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    assert!(
        run.stdout
            .ends_with("\n  pravel migration:run --database MainDb\n"),
        "{}",
        run.stdout
    );
    let file = project.only("shop/src/migrations", "_add_a.rs");
    assert!(
        run.stdout
            .contains(&format!("created  src/migrations/{file}\n")),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains("left out: a.b: another type\n"),
        "{}",
        run.stdout
    );
    assert_eq!(
        project.read(&format!("shop/src/migrations/{file}")),
        include_str!("expected/generated_migration.rs").replace("\r\n", "\n")
    );
    let migrator = project.read("shop/src/migrations/mod.rs");
    assert!(migrator.contains("_add_a::Migration)"), "{migrator}");

    std::thread::sleep(std::time::Duration::from_millis(1100));
    let run = project.run(&["migration:generate", "more", "--json"]);
    assert_eq!(run.code, 0, "{}{}", run.stdout, run.stderr);
    let file = project.only("shop/src/migrations", "_more.rs");
    assert_eq!(run.json()["file"], format!("src/migrations/{file}"));
    assert_eq!(run.json()["updated"], json!(["src/migrations/mod.rs"]));
}

/// CO19: a migration is never registered in the `Migrator` of another database, and nothing is built to find that out.
#[test]
fn co19_the_migrator_of_another_database() {
    let project = Project::with_database("other-migrator");
    let main = MAIN_DB.replace(
        "Ok(OrmOptions::new(\"sqlite:app.db\"))",
        "Ok(OrmOptions::new(\"sqlite:app.db\").migrations::<crate::migrations::Migrator>())",
    );
    let logs = MAIN_DB
        .replace("MainDb", "LogDb")
        .replace("//! Database.\n", "")
        .replace(
            "Ok(OrmOptions::new(\"sqlite:app.db\"))",
            "Ok(OrmOptions::new(\"sqlite:logs.db\").entities(|list| list))",
        );
    project.write("shop/src/database.rs", &format!("{main}{logs}"));
    project.write(
        "shop/src/lib.rs",
        "pub mod database;\npub mod migrations;\n",
    );
    project.write("shop/src/migrations.rs", MIGRATOR);
    for command in ["migration:generate", "migration:create"] {
        let error = project.refused(&[command, "add-logs", "--database", "LogDb"], 1);
        assert!(error.contains("migrator of `MainDb`"), "{error}");
    }

    // A database that only the tool knows.
    project.write("shop/examples/orm.rs", TOOL);
    let error = project.refused(&["migration:generate", "a", "--database", "Other"], 1);
    assert!(error.contains("no database `Other`"), "{error}");
}

/// Declares `MainDb` with the migrator of the library, after `head`, and then `second`, a whole other database.
fn two_databases(project: &Project, head: &str, second: &str) {
    let main = MAIN_DB.replace(
        "Ok(OrmOptions::new(\"sqlite:app.db\"))",
        "Ok(OrmOptions::new(\"sqlite:app.db\").migrations::<crate::migrations::Migrator>())",
    );
    project.write("shop/src/database.rs", &format!("{main}{head}{second}"));
    project.write(
        "shop/src/lib.rs",
        "pub mod database;\npub mod migrations;\n",
    );
    project.write("shop/src/migrations.rs", MIGRATOR);
}

/// A second database `name` whose `create` returns `options`.
fn second_database(name: &str, options: &str) -> String {
    MAIN_DB
        .replace("MainDb", name)
        .replace("//! Database.\n", "")
        .replace("Ok(OrmOptions::new(\"sqlite:app.db\"))", options)
}

/// CO19: a `Migrator` of another crate, written in full or imported, is not the one of the library with the same name.
#[test]
fn co19_the_migrator_of_another_crate() {
    let project = Project::with_database("other-crate");
    for (head, path) in [
        ("", "reports_migrations::Migrator"),
        ("", "::reports_migrations::Migrator"),
        ("use reports_migrations::Migrator;\n", "Migrator"),
        (
            "use reports_migrations::{Migrator as Reports};\n",
            "Reports",
        ),
        ("use reports_migrations::*;\n", "Migrator"),
    ] {
        let options = format!("Ok(OrmOptions::new(\"sqlite:r.db\").migrations::<{path}>())");
        two_databases(&project, head, &second_database("ReportsDb", &options));
        for command in ["migration:generate", "migration:create"] {
            let error = project.refused(&[command, "x", "--database", "ReportsDb"], 1);
            assert!(
                error.contains("`ReportsDb` runs the migrations of"),
                "{error}"
            );
        }
    }
}

/// CO19: among several databases, one that pravel sees naming no migrator gets none of another database, however the
/// other one names its own.
#[test]
fn co19_no_migrator_among_several_databases() {
    let project = Project::with_database("several-unnamed");
    let logs = second_database("LogDb", "Ok(OrmOptions::new(\"sqlite:logs.db\"))");
    for main in [
        "type M = crate::migrations::Migrator;\n\
         impl ModuleOptions for MainDb {\n    type Options = OrmOptions;\n    async fn create((): ()) -> \
         Result<OrmOptions> {\n        Ok(OrmOptions::new(\"a\").migrations::<M>())\n    }\n}\n",
        "fn options() -> OrmOptions {\n    OrmOptions::new(\"a\").migrations::<crate::migrations::Migrator>()\n}\n\
         impl ModuleOptions for MainDb {\n    type Options = OrmOptions;\n    async fn create((): ()) -> \
         Result<OrmOptions> {\n        Ok(options())\n    }\n}\n",
    ] {
        two_databases(&project, "", "");
        project.write(
            "shop/src/database.rs",
            &format!("pub struct MainDb;\n{main}{logs}"),
        );
        for command in ["migration:generate", "migration:create"] {
            let error = project.refused(&[command, "x", "--database", "LogDb"], 1);
            assert!(
                error.contains(".migrations::<crate::migrations::Migrator>()"),
                "{error}"
            );
        }
    }
}

/// CO9: a name that the options import, rename or get from a glob or a re-export leads to the migrator of the library.
#[test]
fn co9_an_imported_migrator() {
    for (at, (head, path, has_second)) in [
        ("use crate::migrations::Migrator;\n", "Migrator", true),
        ("use crate::migrations::Migrator as M;\n", "M", true),
        ("use crate::migrations;\n", "migrations::Migrator", true),
        ("use crate::migrations::*;\n", "Migrator", true),
        ("", "shop::migrations::Migrator", true),
        ("", "super::migrations::Migrator", true),
        ("use pravel_orm::prelude::*;\n", "crate::Migrator", true),
        ("use unknown_crate::*;\n", "Migrator", false),
    ]
    .into_iter()
    .enumerate()
    {
        let project = Project::with_database(&format!("imported-{at}"));
        let options = format!("Ok(OrmOptions::new(\"sqlite:r.db\").migrations::<{path}>())");
        let second = second_database("ReportsDb", &options);
        two_databases(&project, head, &second);
        if !has_second {
            project.write("shop/src/database.rs", &format!("{head}{second}"));
        }
        project.write(
            "shop/src/lib.rs",
            "pub mod database;\npub mod migrations;\npub use migrations::Migrator;\n",
        );
        let run = project.run(&["migration:create", "x", "--database", "ReportsDb"]);
        assert_eq!(run.code, 0, "{head}{path}: {}{}", run.stdout, run.stderr);
        assert!(
            project
                .read("shop/src/migrations.rs")
                .contains("::Migration)"),
            "{head}{path}"
        );
    }
}

/// CO21: an error of the tool is passed on, and in an application without a migration the way to the first one is told.
#[test]
fn co21_the_error_of_generate() {
    let project = Project::with_database("generate-error");
    project.write("code", "1");
    let pending = "1 migration has not run. Run `pravel migration:run` first";
    let answer = json!({"database": "MainDb", "kind": "SQLite", "error": pending}).to_string();
    project.write("answer", &answer);
    let run = project.run(&["migration:generate", "a"]);
    assert_eq!((run.code, run.stdout.as_str()), (1, ""), "{}", run.stderr);
    assert!(
        run.stderr.contains(&format!("error: {pending}\n")),
        "{}",
        run.stderr
    );
    let run = project.run(&["migration:generate", "a", "--json"]);
    assert_eq!(run.code, 1);
    assert_eq!(run.json()["error"], pending);

    let missing = "no file. `migration:run` creates the file when the URL has `mode=rwc`";
    project.write("answer", &json!({ "error": missing }).to_string());
    let run = project.run(&["migration:generate", "a", "--json"]);
    let error = run.json()["error"].as_str().unwrap().to_owned();
    assert!(
        error.contains("run `pravel migration:create <name>`"),
        "{error}"
    );
}

/// CO4, CO21 to CO23: the other commands pass the flags that were typed and no other, and the answer through.
#[test]
fn co21_the_flags_and_answers_of_part_2() {
    let project = Project::with_database("part2-flags");
    for (args, passed, answer) in [
        (
            &["migration:generate", "--check"][..],
            &["migration:generate", "--database", "MainDb", "--check"][..],
            "",
        ),
        (
            &["schema:sync"],
            &["schema:sync", "--database", "MainDb"],
            "",
        ),
        (
            &[
                "schema:sync",
                "--allow-drops",
                "--beside-migrations",
                "--confirm",
                "app",
            ],
            &[
                "schema:sync",
                "--database",
                "MainDb",
                "--allow-drops",
                "--beside-migrations",
                "--confirm",
                "app",
            ],
            "",
        ),
        (
            &["schema:drop", "--json"],
            &["schema:drop", "--database", "MainDb", "--json"],
            "{\"database\":\"MainDb\",\"kind\":\"SQLite\",\"tables\":[\"a\"],\"dropped\":false}",
        ),
        (
            &["schema:log", "--json"],
            &["schema:log", "--database", "MainDb", "--json"],
            "{\"database\":\"MainDb\",\"kind\":\"SQLite\",\"up\":[],\"left_out\":[],\"sync\":[{\"sql\":\"x\",\"drops\":true}]}",
        ),
        (
            &["schema:sync", "--json"],
            &["schema:sync", "--database", "MainDb", "--json"],
            "{\"database\":\"MainDb\",\"kind\":\"SQLite\",\"statements\":[],\"done\":false,\"refused\":\"why\",\"left_out\":[]}",
        ),
    ] {
        project.write("answer", answer);
        project.write("code", "1");
        let run = project.run(args);
        assert_eq!(run.code, 1, "{args:?}: {}{}", run.stdout, run.stderr);
        let started = project.started().unwrap();
        assert_eq!(started[5], "--", "{started:?}");
        assert_eq!(&started[6..], passed, "{args:?}");
        if !answer.is_empty() {
            assert_eq!(run.stdout, format!("{answer}\n"), "{args:?}");
        }
    }
}
