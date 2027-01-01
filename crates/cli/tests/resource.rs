//! Runs `pravel generate resource <name> <field:type>..` on projects made by hand, and, on request, builds an
//! application that it wrote. Only `cargo metadata --no-deps` and `rustfmt` run here: nothing is resolved or built
//! outside the tests that are marked `ignore`.

// Clippy allows `unwrap` in test functions only, not in the helpers they share.
#![allow(clippy::unwrap_used)]

mod common;

use std::{
    fs,
    path::{Path, PathBuf},
    process::Command,
};

use common::{extensions, patch_pravel};

/// What a run of `pravel` printed and how it ended.
struct Run {
    /// The exit code.
    code: i32,
    /// Standard output.
    stdout: String,
    /// Standard error.
    stderr: String,
}

/// The dependencies of a project that has everything the fields need.
const COMPLETE: &str = r#"
[dependencies]
pravel-orm = { version = "0.3", features = ["sqlite", "migrations"] }
pravel-validation = "0.3"

[dev-dependencies]
pravel-testing = "0.3"
tokio = { version = "1", features = ["macros", "rt"] }
"#;

/// The arguments for the resource of the design.
const PRODUCTS: &[&str] = &[
    "generate",
    "resource",
    "products",
    "name:string:unique",
    "price:i64",
    "stock:i64",
];

/// Every type, required, optional and, where it can be, unique.
const EVERY_TYPE: &str = "order:i64 group:string:unique title:string note:string:unique:optional body:text \
    memo:text:optional quantity:i32 extra:i32:unique:optional total:i64:unique weight:f64 tax:f64:optional paid:bool \
    gift:bool:optional due:date shipped:date:unique:optional placed_at:datetime \
    last_time_it_was_paid:datetime:unique:optional token:uuid coupon:uuid:unique:optional price:decimal \
    fee:decimal:optional meta:json tags:json:optional";

/// A folder of the temporary folder that is removed when the test ends.
struct Project(PathBuf);

impl Project {
    /// Writes a package `shop` as `pravel new` shapes it, with these dependency tables.
    fn new(test: &str, dependencies: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("pravel-resource-{}-{test}", std::process::id()));
        fs::remove_dir_all(&dir).ok();
        let project = Self(dir);
        let package = "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
        project.write("Cargo.toml", &format!("{package}{dependencies}"));
        project.write(".gitignore", "/target\n");
        project.write("src/lib.rs", "//! App.\n\npub mod app_module;\n");
        project.write(
            "src/app_module.rs",
            "//! Root.\n\nuse pravel::prelude::*;\n\n/// Root.\n#[module()]\npub struct AppModule;\n",
        );
        project
    }

    /// Writes a file of the project.
    fn write(&self, file: &str, text: &str) {
        let path = self.0.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    /// Reads a file of the project.
    fn read(&self, file: &str) -> String {
        fs::read_to_string(self.0.join(file)).unwrap()
    }

    /// Runs `pravel` in the project.
    fn run(&self, args: &[&str]) -> Run {
        run(
            &mut Command::new(env!("CARGO_BIN_EXE_pravel")),
            &self.0,
            args,
        )
    }

    /// Runs `pravel` and expects it to succeed.
    fn generate(&self, args: &[&str]) -> String {
        let run = self.run(args);
        assert_eq!(run.code, 0, "{args:?}: {}", run.stderr);
        run.stdout
    }

    /// Runs `pravel` and expects it to fail with exit code 1 and to change nothing. Returns what it said.
    fn refused(&self, args: &[&str]) -> String {
        let before = self.snapshot();
        let run = self.run(args);
        assert_eq!(run.code, 1, "{args:?}: {}{}", run.stdout, run.stderr);
        assert_eq!(self.snapshot(), before, "{args:?}");
        run.stderr
    }

    /// The path of the only migration that creates the table `name`.
    fn migration(&self, folder: &str, name: &str) -> String {
        let end = format!("_create_{name}.rs");
        let found: Vec<String> = fs::read_dir(self.0.join(folder))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|file| file.ends_with(&end))
            .collect();
        assert_eq!(
            found.len(),
            1,
            "migrations of {name} in {folder}: {found:?}"
        );
        format!("{folder}/{}", found.concat())
    }

    /// Lists every file of the project with its content, in a stable order.
    fn snapshot(&self) -> Vec<(PathBuf, String)> {
        let mut found = Vec::new();
        let mut folders = vec![self.0.clone()];
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).unwrap() {
                let path = entry.unwrap().path();
                match path.is_dir() {
                    true => folders.push(path),
                    false => found.push((path.clone(), fs::read_to_string(path).unwrap())),
                }
            }
        }
        found.sort();
        found
    }

    /// Fails when `rustfmt` would change a file of the project.
    fn assert_formatted(&self) {
        let status = Command::new(env!("CARGO"))
            .args(["fmt", "--check"])
            .current_dir(&self.0)
            .status()
            .unwrap();
        assert!(status.success());
    }
}

impl Drop for Project {
    /// Removes the folder.
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).ok();
    }
}

/// Runs `command` in `dir` with these arguments.
fn run(command: &mut Command, dir: &Path, args: &[&str]) -> Run {
    let output = command.args(args).current_dir(dir).output().unwrap();
    Run {
        code: output.status.code().unwrap(),
        stdout: String::from_utf8(output.stdout).unwrap(),
        stderr: String::from_utf8(output.stderr).unwrap(),
    }
}

/// The arguments of `generate resource` for `name` with these fields, separated by spaces.
fn resource<'a>(name: &'a str, fields: &'a str) -> Vec<&'a str> {
    let mut args = vec!["generate", "resource", name];
    args.extend(fields.split_whitespace());
    args
}

/// GR1: without fields no program is run.
#[test]
fn gr1_without_fields_nothing_is_run() {
    let project = Project::new("gr1", "");
    let without_cargo = |args: &[&str]| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_pravel"));
        run(command.env("CARGO", "no-such-program"), &project.0, args)
    };
    let done = without_cargo(&["generate", "resource", "cats"]);
    assert_eq!(done.code, 0, "{}", done.stderr);
    let done = without_cargo(PRODUCTS);
    assert_eq!(done.code, 1);
    assert!(
        done.stderr.contains("no-such-program was not found"),
        "{}",
        done.stderr
    );
}

/// GR2, GR12: wrong fields are told together and without the usage text; `--database` needs fields.
#[test]
fn gr2_wrong_fields() {
    let project = Project::new("gr2", COMPLETE);
    let error = project.refused(&resource("products", "price:number inStock:bool"));
    assert!(
        error.starts_with("error: 2 fields are wrong. Nothing was changed\n"),
        "{error}"
    );
    assert!(error.contains("write the name as `in_stock`"), "{error}");
    assert!(!error.contains("Usage:"), "{error}");
    let error = project.refused(&["g", "res", "products", "--database", "MainDb"]);
    assert!(error.contains("Give the resource fields"), "{error}");
    for args in [
        &["g", "res", "products", "a:i64", "--database"][..],
        &["g", "res", "products", "a:i64", "--database="],
        &["g", "res", "products", "a:i64", "--what"],
        &["g", "res"],
    ] {
        assert_eq!(project.run(args).code, 2, "{args:?}");
    }
}

/// GR3, GR10: names that are taken, and files that are there.
#[test]
fn gr3_and_gr10_refusals() {
    let project = Project::new("gr10", COMPLETE);
    for name in ["options", "values", "types", "database", "migrations"] {
        let error = project.refused(&resource(name, "a:i64"));
        assert!(
            error.contains("Nothing was changed. Choose another name"),
            "{error}"
        );
    }
    for file in [
        "tests/products.rs",
        "src/products.rs",
        "src/products/notes.rs",
    ] {
        project.write(file, "");
        let error = project.refused(PRODUCTS);
        assert!(error.contains("already exists"), "{error}");
        fs::remove_file(project.0.join(file)).unwrap();
        fs::remove_dir(project.0.join("src/products")).ok();
    }
    project.generate(PRODUCTS);
    let error = project.refused(PRODUCTS);
    assert!(error.contains("already exists"), "{error}");
}

/// GR4, GR5: a binary only, and missing packages with the lines that add them.
#[test]
fn gr4_and_gr5_what_the_project_lacks() {
    let project = Project::new("gr5", "[dev-dependencies]\npravel-testing = \"0.3\"\n");
    let error = project.refused(PRODUCTS);
    assert_eq!(
        error,
        "error: the fields need packages that this project does not have. Nothing was changed. Run this, then the \
         same command again:\n  \
         pravel add pravel-orm pravel-validation -F pravel-orm/sqlite,pravel-orm/migrations\n  \
         pravel add -D tokio -F tokio/macros,tokio/rt\n"
    );
    fs::rename(project.0.join("src/lib.rs"), project.0.join("src/main.rs")).unwrap();
    let error = project.refused(PRODUCTS);
    assert!(error.contains("need a library"), "{error}");
}

/// GR8: every file of the example of the design, as a whole.
#[test]
fn gr8_the_files_of_the_example() {
    let project = Project::new("gr8", COMPLETE);
    let output = project.generate(PRODUCTS);
    let migration = project.migration("src/migrations", "products");
    let module = migration
        .trim_start_matches("src/migrations/")
        .trim_end_matches(".rs")
        .to_owned();
    let expected = [
        (
            "src/products/mod.rs",
            include_str!("expected/products/mod.rs"),
        ),
        (
            "src/products/product_entity.rs",
            include_str!("expected/products/product_entity.rs"),
        ),
        (
            "src/products/dto.rs",
            include_str!("expected/products/dto.rs"),
        ),
        (
            "src/products/products_service.rs",
            include_str!("expected/products/products_service.rs"),
        ),
        (
            "src/products/products_controller.rs",
            include_str!("expected/products/products_controller.rs"),
        ),
        (
            "src/products/products_module.rs",
            include_str!("expected/products/products_module.rs"),
        ),
        ("src/database/mod.rs", include_str!("expected/database.rs")),
        (
            "src/migrations/mod.rs",
            include_str!("expected/migrator.rs"),
        ),
        (migration.as_str(), include_str!("expected/migration.rs")),
        ("tests/products.rs", include_str!("expected/test.rs")),
    ];
    for (file, text) in expected {
        // The migration is named after the time of the run.
        let found = project
            .read(file)
            .replace(&module, "m20261230_101500_create_products");
        assert_eq!(found, text.replace("\r\n", "\n"), "{file}");
    }
    assert_eq!(
        project.read("src/lib.rs"),
        "//! App.\n\npub mod app_module;\npub mod database;\npub mod migrations;\npub mod products;\n"
    );
    assert!(
        project
            .read("src/app_module.rs")
            .contains("imports = [ProductsModule]")
    );
    assert_eq!(project.read(".gitignore"), "/target\n/app.db*\n");
    assert!(
        output.ends_with(
            "updated  src/app_module.rs\nThe entity is `Product`.\n\
             The table is created by the migration when the application starts.\n\n\
             Next steps:\n  pravel check\n  pravel start\n"
        ),
        "{output}"
    );
    project.assert_formatted();
}

/// GR8, GR9, GR11: every type, long names, further resources in the same project, and the notes.
#[test]
fn gr8_every_type_and_more_resources() {
    let project = Project::new("every", COMPLETE);
    project.generate(PRODUCTS);
    let output = project.generate(&resource("order-items", EVERY_TYPE));
    assert!(
        output.contains("tests/order_items.rs runs every migration on SQLite"),
        "{output}"
    );
    assert!(output.contains("SQLite stores a `decimal`"), "{output}");
    let migrator = project.read("src/migrations/mod.rs");
    assert_eq!(
        migrator.matches("            Box::new(m").count(),
        2,
        "{migrator}"
    );
    project.generate(&resource("news", "headline:string:optional"));
    project.generate(&resource(
        "abcdefghijklmnopqrst",
        "abcdefghijklmnopqrst:datetime:unique:optional",
    ));
    project.generate(&resource(
        "abcdefghijklmnopqrss",
        "abcdefghijklmnopqrst:uuid:unique",
    ));
    project.generate(&resource("carts", "a:json"));
    project.assert_formatted();
}

/// GR7, GR8, GR11: a migrator of the project: where its migration goes, a body that is not edited, and options that do
/// not run it.
#[test]
fn gr7_the_migrator_of_the_project() {
    let project = Project::new("migrator", COMPLETE);
    project.write(
        "src/lib.rs",
        "//! App.\n\npub mod app_module;\npub mod db;\npub mod schema;\n",
    );
    project.write(
        "src/db.rs",
        "pub struct Main;\nimpl ModuleOptions for Main {\n    type Options = OrmOptions;\n}\n",
    );
    let schema = "pub struct Schema;\nimpl MigratorTrait for Schema {\n    fn migrations() -> Vec<Box<dyn \
                  MigrationTrait>> {\n        vec![]\n    }\n}\n";
    project.write("src/schema.rs", schema);
    let output = project.generate(PRODUCTS);
    assert!(
        output.contains(
            "note: nothing runs the migrations of `Main` yet. Add `.migrations::<crate::schema::Schema>()`"
        ),
        "{output}"
    );
    let migration = project.migration("src/schema", "products");
    let module = migration
        .trim_start_matches("src/schema/")
        .trim_end_matches(".rs");
    let edited = project.read("src/schema.rs");
    assert!(edited.contains(&format!("pub mod {module};\n")), "{edited}");
    assert!(
        edited.contains(&format!("vec![Box::new({module}::Migration)]")),
        "{edited}"
    );
    let test = project.read("tests/products.rs");
    assert!(test.contains("use shop::db::Main;\n"), "{test}");
    assert!(test.contains(".migrations::<Schema>()"), "{test}");

    // Another body: the file is left alone, and the migration is written all the same.
    project.write("src/schema.rs", &schema.replace("vec![]", "Vec::new()"));
    let output = project.generate(&resource("carts", "a:i64"));
    assert!(
        output.contains("not changed: src/schema.rs has a `fn migrations()`"),
        "{output}"
    );
    let pending = "The table is created only after the lines above are added to `src/schema.rs`.";
    assert!(output.contains(pending), "{output}");
    assert!(!output.contains("is created by the migration"), "{output}");
    assert_eq!(
        project.read("src/schema.rs"),
        schema.replace("vec![]", "Vec::new()")
    );
    project.migration("src/schema", "carts");
}

/// GR6, GR12: a database that is private or unknown, and several of them.
#[test]
fn gr6_and_gr12_the_database() {
    let project = Project::new("database", COMPLETE);
    let marker = |name: &str| {
        format!(
            "pub struct {name};\nimpl ModuleOptions for {name} {{\n    type Options = OrmOptions;\n}}\n"
        )
    };
    project.write(
        "src/lib.rs",
        &format!("pub mod app_module;\n{}{}", marker("A"), marker("B")),
    );
    let error = project.refused(PRODUCTS);
    assert!(error.contains("Choose one with --database A"), "{error}");
    let mut args = PRODUCTS.to_vec();
    args.extend(["--database", "C"]);
    let error = project.refused(&args);
    assert!(error.contains("The databases: A, B"), "{error}");
    args.truncate(PRODUCTS.len());
    args.push("--database=B");
    project.generate(&args);
    assert!(
        project
            .read("src/products/products_module.rs")
            .contains("use crate::B;\n")
    );
}

/// CO24, GR7: among several databases, the migrator of another one is not used for the one that names none.
#[test]
fn gr7_the_migrator_of_another_database() {
    let project = Project::new("others-migrator", COMPLETE);
    let migrator = "pub struct Schema;\nimpl MigratorTrait for Schema {\n    fn migrations() -> \
                    Vec<Box<dyn MigrationTrait>> {\n        vec![]\n    }\n}\n";
    let first = marker(
        "A",
        "Ok(OrmOptions::new(\"a\").migrations::<crate::Schema>())",
    );
    let second = marker("B", "Ok(OrmOptions::new(\"b\"))");
    project.write(
        "src/lib.rs",
        &format!("pub mod app_module;\npub struct A;\n{first}pub struct B;\n{second}{migrator}"),
    );
    let mut args = PRODUCTS.to_vec();
    args.push("--database=B");
    let error = project.refused(&args);
    assert!(error.contains("migrator of `A`"), "{error}");
}

/// The start of a marker named `name` whose options have this body of `create`.
fn marker(name: &str, body: &str) -> String {
    format!(
        "impl ModuleOptions for {name} {{\n    type Options = OrmOptions;\n    async fn create((): ()) -> \
         Result<OrmOptions> {{\n        {body}\n    }}\n}}\n"
    )
}

/// GR8: the migrator in `src/lib.rs` is edited with the other lines of that file, or the output says that it was not.
#[test]
fn gr8_a_migrator_in_the_crate_root() {
    let project = Project::new("in-root", COMPLETE);
    let library = |body: &str| {
        format!(
            "//! App.\n\npub mod app_module;\n\npub struct Migrator;\n\nimpl MigratorTrait for Migrator {{\n    \
             fn migrations() -> Vec<Box<dyn MigrationTrait>> {{\n        {body}\n    }}\n}}\n"
        )
    };
    project.write("src/lib.rs", &library("vec![]"));
    let output = project.generate(PRODUCTS);
    assert!(output.contains("is created by the migration"), "{output}");
    assert!(
        project.read("src/lib.rs").contains("::Migration)]"),
        "{output}"
    );

    project.write("src/lib.rs", &library("Vec::new()"));
    fs::remove_dir_all(project.0.join("src/database")).unwrap();
    let output = project.generate(&resource("carts", "a:i64"));
    let pending = "created only after the lines above are added to `src/lib.rs`";
    assert!(output.contains(pending), "{output}");
    let edited = project.read("src/lib.rs");
    assert!(edited.contains("pub mod carts;\n"), "{edited}");
}

/// GR7: options that only name the migrator use it, and the command to run is told.
#[test]
fn gr7_a_migrator_that_is_only_named() {
    let project = Project::new("named", COMPLETE);
    let body = "Ok(OrmOptions::new(\"x\").migrator::<crate::Schema>())";
    let schema = "pub struct Schema;\nimpl MigratorTrait for Schema {\n    fn migrations() -> Vec<Box<dyn \
                  MigrationTrait>> {\n        vec![]\n    }\n}\n";
    let library = format!(
        "pub mod app_module;\npub mod other;\npub struct Main;\n{}{schema}",
        marker("Main", body)
    );
    project.write("src/other.rs", &schema.replace("Schema", "Other"));
    project.write("src/lib.rs", &library);
    let output = project.generate(PRODUCTS);
    assert!(
        output.contains("Run `pravel migration:run --database Main` to create the table."),
        "{output}"
    );
    assert!(!output.contains(".migrations::<"), "{output}");
    // CO24: the database that is there lists the new entity.
    let listed = ".entities(|list| list.register(crate::products::Product))";
    assert!(project.read("src/lib.rs").contains(listed), "{output}");
    assert!(
        project
            .read("tests/products.rs")
            .contains(".migrations::<Schema>()")
    );
}

/// CO24: when `src/lib.rs` cannot be edited, the database does not list an entity that would have no path.
#[test]
fn co24_the_entity_depends_on_the_crate_root() {
    let project = Project::new("root-first", COMPLETE);
    project.write("src/lib.rs", "\u{feff}pub mod app_module;\npub mod db;\n");
    let database = marker("Main", "Ok(OrmOptions::new(\"x\"))");
    let database = database.replace("impl ModuleOptions", "pub struct Main;\nimpl ModuleOptions");
    project.write("src/db.rs", &database);
    let output = project.generate(PRODUCTS);
    assert!(
        output.contains("not changed: src/db.rs depends on src/lib.rs"),
        "{output}"
    );
    assert_eq!(project.read("src/db.rs"), database);
}

/// GR3, GR9: the entity is named in the output, and its module as `#[entity]` names it.
#[test]
fn gr9_the_module_of_the_entity() {
    let project = Project::new("modules", COMPLETE);
    for (name, entity, module) in [
        ("top-10-lists", "Top10List", "top10_list"),
        ("a-b-tests", "ABTest", "ab_test"),
        ("movies", "Movy", "movy"),
    ] {
        let output = project.generate(&resource(name, "title:string"));
        assert!(
            output.contains(&format!("The entity is `{entity}`.\n")),
            "{output}"
        );
        let folder = name.replace('-', "_");
        let mod_rs = project.read(&format!("src/{folder}/mod.rs"));
        assert!(
            mod_rs.contains(&format!("{{{entity}, {module}}};")),
            "{mod_rs}"
        );
        let dto = project.read(&format!("src/{folder}/dto.rs"));
        assert!(dto.contains(&format!("\"{module}::ActiveModel\"")), "{dto}");
    }
    project.assert_formatted();
}

/// GR1, GR10: a `mod` of the feature that would keep its folder from being compiled is refused.
#[test]
fn gr10_a_mod_of_the_feature() {
    let project = Project::new("mod", COMPLETE);
    for line in ["pub mod products {}", "#[cfg(unix)]\npub mod products {}"] {
        project.write("src/lib.rs", &format!("pub mod app_module;\n{line}\n"));
        let error = project.refused(PRODUCTS);
        assert!(error.contains("would not be compiled"), "{error}");
    }
}

/// GR6: a database or a migrator whose type is not found, or is an enum, and a database of another crate.
#[test]
fn gr6_types_and_databases_from_elsewhere() {
    let project = Project::new("elsewhere", COMPLETE);
    let library = |rest: &str| format!("pub mod app_module;\n{rest}");
    let body = "Ok(OrmOptions::new(\"x\"))";
    project.write(
        "src/lib.rs",
        &library(&format!("pub enum Main {{}}\n{}", marker("Main", body))),
    );
    project.generate(PRODUCTS);
    assert!(
        project
            .read("src/products/products_module.rs")
            .contains("use crate::Main;\n")
    );

    let generic = format!("pub struct Db<T>(T);\n{}", marker("Db<u8>", body));
    let macro_made = marker("Hidden", body);
    let migrator = "impl MigratorTrait for Hidden {}\n".to_owned();
    for (source, named) in [
        (generic, "Db"),
        (macro_made, "Hidden"),
        (migrator, "Hidden"),
    ] {
        project.write("src/lib.rs", &library(&source));
        let error = project.refused(&resource("carts", "a:i64"));
        assert!(error.contains("`src/lib.rs` has `impl "), "{error}");
        assert!(error.contains(&format!("for {named}`")), "{error}");
    }

    let uses = "#[module(imports = [OrmModule<shared::MainDb>])]\npub struct Other;\n";
    project.write("src/lib.rs", &library(uses));
    let error = project.refused(&resource("carts", "a:i64"));
    assert!(
        error.contains("`src/lib.rs` uses `OrmModule<MainDb>`"),
        "{error}"
    );
}

/// GR6: two `impl` blocks of one database under `#[cfg]` are one, and a name that the files import is refused.
#[test]
fn gr6_alternatives_and_taken_names_of_a_database() {
    let project = Project::new("alternatives", COMPLETE);
    let body = "Ok(OrmOptions::new(\"x\"))";
    let both = format!(
        "pub mod app_module;\npub struct Main;\n#[cfg(unix)]\n{}#[cfg(not(unix))]\n{}",
        marker("Main", body),
        marker("Main", body)
    );
    project.write("src/lib.rs", &both);
    project.generate(PRODUCTS);

    let taken = format!(
        "pub mod app_module;\npub struct Database;\n{}",
        marker("Database", body)
    );
    project.write("src/lib.rs", &taken);
    let error = project.refused(&resource("carts", "a:i64"));
    assert!(
        error.contains("`crate::Database` has the name of a type"),
        "{error}"
    );
}

/// Section 3: with another database there is no file to fall back to, and `.gitignore` stays.
#[test]
fn gr8_a_database_without_sqlite() {
    let manifest = COMPLETE.replace("\"sqlite\"", "\"postgres\"").replace(
        "[dev-dependencies]\n",
        "[dev-dependencies]\npravel-orm = { version = \"0.3\", features = [\"sqlite\"] }\n",
    );
    let project = Project::new("postgres", &manifest);
    project.generate(PRODUCTS);
    let database = project.read("src/database/mod.rs");
    assert!(
        database.contains("/// Reads `DATABASE_URL`, without which the start fails."),
        "{database}"
    );
    assert!(
        database
            .contains("        let url = std::env::var(\"DATABASE_URL\").unwrap_or_default();\n"),
        "{database}"
    );
    assert!(!database.contains("app.db"), "{database}");
    assert_eq!(project.read(".gitignore"), "/target\n");
    project.assert_formatted();
}

/// Section 3, EJ1: with `pravel-openapi` the entity is the same: it needs neither serde nor schemars.
#[test]
fn gr8_the_entity_is_the_same_with_openapi() {
    let manifest = COMPLETE
        .replace(
            "features = [\"sqlite\", \"migrations\"]",
            "features = [\"sqlite\", \"migrations\", \"openapi\"]",
        )
        .replace(
            "pravel-validation = \"0.3\"",
            "pravel-validation = { version = \"0.3\", features = [\"openapi\"] }",
        )
        .replace(
            "[dev-dependencies]",
            "pravel-openapi = \"0.3\"\n\n[dev-dependencies]",
        );
    let project = Project::new("schema", &manifest);
    project.generate(PRODUCTS);
    let expected = include_str!("expected/products/product_entity.rs").replace("\r\n", "\n");
    assert_eq!(project.read("src/products/product_entity.rs"), expected);
}

/// Section 2.1, 0.11 without serde: no file names serde, serde_json or schemars, and a `text` column says so to pravel.
#[test]
fn gr8_no_file_names_serde() {
    let project = Project::new("no-serde", COMPLETE);
    project.generate(&resource("order-items", EVERY_TYPE));
    for (file, text) in project.snapshot() {
        if file.extension().is_some_and(|one| one == "rs") {
            for word in ["serde", "schemars", "sea_orm(column_type"] {
                assert!(!text.contains(word), "{}: {word}", file.display());
            }
        }
    }
    let entity = project.read("src/order_items/order_item_entity.rs");
    assert!(
        entity.contains("    #[column(type = \"text\")]\n    pub body: String,\n"),
        "{entity}"
    );
}

/// GL11: a database that a `#[global]` module exports is injected without an import.
#[test]
fn gl11_a_resource_beside_a_global_database() {
    let project = Project::new("global", COMPLETE);
    let database = marker("MainDb", "Ok(OrmOptions::new(\"x\"))");
    project.write(
        "src/lib.rs",
        &format!(
            "pub mod app_module;\npub struct MainDb;\n{database}#[global]\n#[module(imports = \
             [OrmModule<MainDb>], exports = [Database<MainDb>])]\npub struct DatabaseModule;\n"
        ),
    );
    project.generate(PRODUCTS);
    let module = project.read("src/products/products_module.rs");
    assert!(module.contains("use pravel_orm::Repository;\n"), "{module}");
    assert!(
        module.contains("#[module(\n    controllers = [ProductsController],"),
        "{module}"
    );
    assert!(!module.contains("OrmModule"), "{module}");
    project.assert_formatted();
}

/// GR10: a folder that cannot be written undoes what was written before it.
#[cfg(unix)]
#[test]
fn gr10_a_folder_that_cannot_be_written() {
    use std::os::unix::fs::PermissionsExt;

    let project = Project::new("unwritable", COMPLETE);
    let tests = project.0.join("tests");
    fs::create_dir(&tests).unwrap();
    fs::set_permissions(&tests, fs::Permissions::from_mode(0o555)).unwrap();
    // The administrator writes anyway.
    if fs::write(tests.join("probe"), "").is_ok() {
        return;
    }
    let error = project.refused(PRODUCTS);
    assert!(
        error.contains("cannot create `tests/products.rs`"),
        "{error}"
    );
    assert!(!project.0.join("src/products").exists());
    fs::set_permissions(&tests, fs::Permissions::from_mode(0o755)).unwrap();
}

/// Makes an application with `pravel new` and these extensions, generates resources in it, and runs `rustfmt`, `lint`
/// and the tests. The build folder stays between runs.
fn build_an_application(test: &str, with_openapi: bool) {
    let project = Project::new(test, "");
    fs::remove_dir_all(&project.0).unwrap();
    fs::create_dir_all(&project.0).unwrap();
    let app = project.0.join("shop");
    let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("resource");
    let succeeds = |dir: &Path, program: &str, args: &[&str]| {
        let status = Command::new(program)
            .args(args)
            .current_dir(dir)
            .env("CARGO", env!("CARGO"))
            .env("CARGO_TARGET_DIR", &target)
            .status()
            .unwrap();
        assert!(status.success(), "{program} {args:?}");
    };
    let pravel = env!("CARGO_BIN_EXE_pravel");
    succeeds(&project.0, pravel, &["new", "shop"]);
    patch_pravel(&app);
    let extensions = extensions();
    let add = |name: &str, features: &str| {
        let folder = extensions.join(name.trim_start_matches("pravel-"));
        let mut args = vec!["add", name, "--path", folder.to_str().unwrap()];
        if !features.is_empty() {
            args.extend(["-F", features]);
        }
        succeeds(&app, pravel, &args);
    };
    add("pravel-orm", "sqlite,migrations");
    add("pravel-validation", "");
    succeeds(&app, pravel, PRODUCTS);
    // The document comes after the first resource, whose sources stay as they are (section 14.5).
    if with_openapi {
        add("pravel-openapi", "");
        add("pravel-orm", "openapi");
        add("pravel-validation", "openapi");
    }
    succeeds(&app, pravel, &resource("order-items", EVERY_TYPE));
    succeeds(&app, pravel, &resource("news", "headline:string:optional"));
    // Names whose module `#[entity]` parts in its own way.
    succeeds(&app, pravel, &resource("top-10-lists", "title:string"));
    succeeds(&app, pravel, &resource("a-b-tests", "title:string"));
    // The test of each changes its last field, so every type is changed once and read back.
    for word in [
        "string", "text", "i32", "i64", "f64", "bool", "date", "datetime", "uuid", "decimal",
        "json",
    ] {
        let field = format!("value:{word}");
        succeeds(&app, pravel, &resource(&format!("{word}-things"), &field));
    }
    if with_openapi {
        let document = r#"//! Asks for the OpenAPI document.

use std::sync::Arc;

use pravel_openapi::{DocumentBuilder, SwaggerModule};
use pravel_orm::{Database, OrmOptions};
use pravel_testing::{Test, request};

use shop::database::MainDb;
use shop::migrations::Migrator;
use shop::order_items::OrderItemsModule;

/// The document has the types of the routes.
#[tokio::test]
async fn document() {
    let options = OrmOptions::new("sqlite::memory:").migrations::<Migrator>();
    let database = Database::<MainDb>::connect(&options).await.unwrap();
    let module = Test::create_testing_module::<OrderItemsModule>()
        .override_provider::<Database<MainDb>>()
        .use_value(Arc::new(database))
        .compile()
        .await
        .unwrap();
    let mut app = module.create_application();
    SwaggerModule::setup("api", &mut app, DocumentBuilder::new().build());
    app.init().await.unwrap();
    let answer = request(&app).get("/api-json").send().await.unwrap();
    assert_eq!(answer.status.as_u16(), 200);
    let document = answer.text();
    assert!(document.contains("CreateOrderItemDto"), "{document}");
    app.close().await.unwrap();
}
"#;
        fs::write(app.join("tests/document.rs"), document).unwrap();
    }
    succeeds(&app, env!("CARGO"), &["fmt", "--check"]);
    succeeds(&app, pravel, &["lint"]);
    succeeds(&app, pravel, &["test"]);
}

/// GR9: what the command writes is formatted, passes `lint` and its tests.
#[test]
#[ignore = "builds a whole application and needs the extensions next to this repository"]
fn gr9_a_generated_crud_passes() {
    build_an_application("gr9", false);
}

/// GR9 with a document: the types have their schemas.
#[test]
#[ignore = "builds a whole application and needs the extensions next to this repository"]
fn gr9_with_openapi() {
    build_an_application("gr9-openapi", true);
}
