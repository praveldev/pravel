//! `generate resource` with fields: what the project must have, read before anything is planned (rules GR4 to GR7 and
//! GR12), and the plan of its files (rules GR3, GR8 and GR11).

use std::{
    collections::HashSet,
    path::{Path, PathBuf},
    time::SystemTime,
};

use proc_macro2::{TokenStream, TokenTree};

use crate::{
    cargo::Cargo,
    commands::{Step, plan_dependent_edit, plan_edit},
    database::{
        DRIVERS, Marker, Need, can_apply, check_packages, databases, implementations, inside,
        listed, migrator, migrator_call, module_folder, refuse_mod, refuse_private, several,
        slashed, stamp, tokens_of,
    },
    fields::{self, Field, FieldType},
    names::Name,
    plan::Plan,
    project::{Project, Requirement},
    resource_templates::{self, Resource},
    sources::{self, Crate},
};

/// What a project has that the files of a resource with fields depend on.
#[derive(Debug)]
pub struct Ground {
    /// The name of the library crate.
    pub krate: String,
    /// The path of the marker of the database, `crate::database::MainDb`, or `None` when it has to be written.
    pub database: Option<String>,
    /// The file and the path of the `Migrator`, or `None` when it has to be written.
    pub migrator: Option<(PathBuf, String)>,
    /// Whether the options of the marker run that migrator at the start.
    pub runs_migrator: bool,
    /// Whether they name it, at the start or for `pravel migration:run`.
    pub names_migrator: bool,
    /// Whether they give a function of their own to run at the start.
    pub runs_function: bool,
    /// Whether the entity needs a schema.
    pub has_openapi: bool,
    /// Whether SQLite is a driver of the application, not only of its tests.
    pub has_sqlite: bool,
    /// The file of the marker, relative to the package. `None` when the marker has to be written, or is in a file
    /// outside the package.
    pub database_file: Option<String>,
}

impl Ground {
    /// Reads the manifest and the sources of the package at `cwd`. `database` is the marker that the user named. Fails
    /// with the commands to run when a package is missing, and when the database or the migrator is not clear.
    pub fn read(
        cargo: &Cargo,
        cwd: &Path,
        fields: &[Field],
        database: Option<&str>,
    ) -> Result<Self, String> {
        if !cwd.join("src/lib.rs").is_file() {
            return Err(
                "the fields need a library, because the test of the resource cannot use a binary. Nothing was \
                 changed. Move the modules from `src/main.rs` into `src/lib.rs`, or leave the fields out"
                    .to_owned(),
            );
        }
        let project = Project::parse(&cargo.metadata(cwd, false)?)?;
        let package = project.select(None, cwd, false)?;
        let needed = needs(&package.requirements, fields);
        check_packages(&package.requirements, &needed, "the fields need")?;
        let library = package.targets.iter().find(|target| {
            target
                .kinds
                .iter()
                .any(|kind| kind.ends_with("lib") || kind == "proc-macro")
        });
        let krate = library.map_or(&package.name, |target| &target.name);
        let krate = krate.replace('-', "_");
        let mut files = HashSet::new();
        let library = sources::read_crate(&cwd.join("src/lib.rs"), &krate, false, &mut files)
            .ok_or(
                "a source of the library cannot be read. Nothing was changed. `pravel check` tells which",
            )?;
        let has = |name: &str, feature: &str| {
            package.requirements.iter().any(|one| {
                !one.is_dev && one.name == name && one.features.iter().any(|on| on == feature)
            })
        };
        let marker = marker(&library, cwd, database)?;
        let migrator = migrator(&library, cwd, marker.as_ref())?;
        refuse_for_test(&library, marker.as_ref(), migrator.as_ref())?;
        let database_file = match &marker {
            Some(one) => databases(&library, cwd, Some(&one.path))?
                .first()
                .and_then(|one| inside(cwd, one.file))
                .map(slashed),
            None => None,
        };
        Ok(Self {
            database_file,
            krate,
            // A marker that is written here runs the migrator.
            runs_migrator: marker.as_ref().is_none_or(|one| one.at_start),
            names_migrator: marker.as_ref().is_none_or(|one| one.runs.is_some()),
            runs_function: marker.as_ref().is_some_and(|one| one.runs_function),
            database: marker.map(|one| one.path),
            migrator,
            has_openapi: package
                .requirements
                .iter()
                .any(|one| !one.is_dev && one.name == "pravel-openapi"),
            has_sqlite: has("pravel-orm", "sqlite"),
        })
    }
}

/// What the command has to add to the crate root and to print, besides the files of the plan.
#[derive(Debug)]
pub struct Planned {
    /// The steps for `src/lib.rs`, beside the one for the feature.
    pub root: Vec<Step>,
    /// What is printed last.
    pub closing: String,
}

/// Plans the files of a resource with fields, except its registration in the application. `now` names the migration.
/// Fails when the name of one row is taken, or a `mod` line in `src/lib.rs` would keep a new file from being compiled.
pub fn plan(
    plan: &mut Plan,
    cwd: &Path,
    name: &Name,
    fields: &[Field],
    ground: &Ground,
    now: SystemTime,
) -> Result<Planned, String> {
    let new_database = "crate::database::MainDb";
    let database = ground.database.as_deref().unwrap_or(new_database);
    let marker = database.rsplit("::").next().unwrap_or(database);
    let one = fields::entity_name(name, marker)?;
    let resource = Resource::new(name, &one, fields, database, ground.has_openapi);
    let (snake, one) = (name.snake(), one.snake());
    let folder = format!("src/{snake}");
    plan.create(format!("{folder}/mod.rs"), resource.mod_rs());
    plan.create(format!("{folder}/{one}_entity.rs"), resource.entity_rs());
    plan.create(format!("{folder}/dto.rs"), resource.dto_rs());
    for (file, text) in [
        ("service", resource.service_rs()),
        ("controller", resource.controller_rs()),
        ("module", resource.module_rs()),
    ] {
        plan.create(format!("{folder}/{snake}_{file}.rs"), text);
    }

    let mut root = Vec::new();
    // A `mod` of the feature that is there already would keep the new folder from being compiled.
    refuse_mod(cwd, &snake, "resource")?;
    let mut declare = |module: &str, what: &str| {
        refuse_mod(cwd, module, what)?;
        root.push(Step::Item(format!("pub mod {module};")));
        Ok::<(), String>(())
    };
    let migration = format!("m{}_create_{snake}", stamp(now));
    let entity = format!("crate::{snake}::{}", resource.entity());
    let migrator = match &ground.migrator {
        Some((_, path)) => path.as_str(),
        None => "crate::migrations::Migrator",
    };
    if ground.database.is_none() {
        declare("database", "database")?;
        plan.create(
            "src/database/mod.rs",
            resource_templates::database_rs(migrator, &entity, ground.has_sqlite),
        );
        if ground.has_sqlite {
            ignore_database(plan, cwd)?;
        }
    }
    // A database that is there gets the entity in its list, so that `migration:generate` compares its table.
    let mut listing = None;
    if ground.database.is_some() {
        let step = Step::Entity {
            marker: marker.to_owned(),
            path: entity.clone(),
        };
        // Without the `mod` line of the feature, the entity has no path that compiles.
        let is_declared = can_apply(
            cwd,
            "src/lib.rs",
            &[Step::Item(format!("pub mod {snake};"))],
        );
        match &ground.database_file {
            Some(file) if !is_declared => {
                plan_dependent_edit(plan, cwd, file, &[step], ("src/lib.rs", false));
            }
            Some(file) if can_apply(cwd, file, std::slice::from_ref(&step)) => {
                listing = Some((file.as_str(), step));
            }
            // It cannot be applied, so this only writes the note.
            Some(file) => {
                plan_edit(plan, cwd, file, &[step]);
            }
            None => plan.note(format!(
                "note: `{database}` is in a file outside this package, which pravel does not change. Add \
                 `.entities(|list| list.register({entity}))` to its `OrmOptions`"
            )),
        }
    }
    // The file whose list of migrations could not be edited.
    let mut unlisted = None;
    let migrations = match &ground.migrator {
        None => {
            declare("migrations", "migrator")?;
            plan.create(
                "src/migrations/mod.rs",
                resource_templates::migrator_rs(&migration),
            );
            PathBuf::from("src/migrations")
        }
        Some((file, _)) => {
            let mut steps = vec![
                Step::Item(format!("pub mod {migration};")),
                Step::Migration(format!("Box::new({migration}::Migration)")),
            ];
            let folder = module_folder(file);
            let file = slashed(file);
            // One file is edited once: the entity goes with the migration when both belong to it.
            if listing.as_ref().is_some_and(|(of, _)| *of == file) {
                steps.extend(listing.take().map(|(_, step)| step));
            }
            // The crate root is edited once, with the lines of the command, when these steps work on it.
            if file == "src/lib.rs" && can_apply(cwd, &file, &steps) {
                root.extend(steps);
            } else if !plan_edit(plan, cwd, &file, &steps) {
                unlisted = Some(file);
            }
            folder
        }
    };
    if let Some((file, step)) = listing {
        if file == "src/lib.rs" {
            root.push(step);
        } else {
            plan_edit(plan, cwd, file, &[step]);
        }
    }
    plan.create(
        format!("{}/{migration}.rs", slashed(&migrations)),
        resource.migration_rs(),
    );
    plan.create(
        format!("tests/{snake}.rs"),
        resource.test_rs(&ground.krate, migrator),
    );

    let table = match (&unlisted, ground.runs_migrator, ground.names_migrator) {
        (Some(file), ..) => {
            format!("The table is created only after the lines above are added to `{file}`.")
        }
        (None, true, _) => {
            "The table is created by the migration when the application starts.".to_owned()
        }
        (None, false, true) => format!(
            "`{marker}` does not run its migrations at the start. Run `pravel migration:run --database {marker}` to \
             create the table."
        ),
        (None, false, false) => format!(
            "note: nothing runs the migrations of `{marker}` yet. Add `{}` to its `OrmOptions`",
            migrator_call(migrator, ground.runs_function)
        ),
    };
    let mut closing = format!("The entity is `{}`.\n{table}", resource.entity());
    if ground.migrator.is_some() {
        closing += &format!(
            "\nnote: tests/{snake}.rs runs every migration on SQLite. One with SQL of another database fails there"
        );
    }
    if ground.has_sqlite && fields.iter().any(|field| field.kind == FieldType::Decimal) {
        closing += "\nnote: SQLite stores a `decimal` as a floating-point number, which keeps about 15 digits";
    }
    closing += "\n\nNext steps:\n  pravel check\n  pravel start";
    Ok(Planned { root, closing })
}

/// Keeps the database file of a development build out of Git, when there is a `.gitignore` without the line.
fn ignore_database(plan: &mut Plan, cwd: &Path) -> Result<(), String> {
    let text = match std::fs::read_to_string(cwd.join(".gitignore")) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => {
            return Err(format!(
                "cannot read `.gitignore`: {error}. Nothing was changed"
            ));
        }
    };
    let line = "/app.db*";
    if text.lines().any(|one| one.trim() == line) {
        return Ok(());
    }
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let before = match text.is_empty() || text.ends_with('\n') {
        true => "",
        false => eol,
    };
    plan.edit(".gitignore", format!("{text}{before}{line}{eol}"));
    Ok(())
}

/// The list of the packages and features that the files of these fields need (section 2.2 of the design): the one
/// place that says it. `present` is what the manifest has.
fn needs(present: &[Requirement], fields: &[Field]) -> Vec<Need> {
    let normal = |name: &str| present.iter().find(|one| !one.is_dev && one.name == name);
    let has_driver = |driver: &str| {
        normal("pravel-orm").is_some_and(|orm| orm.features.iter().any(|on| on == driver))
    };
    let need = |package, features: &[&'static str], is_dev| Need {
        package,
        features: features.to_vec(),
        is_dev,
    };
    let mut orm = need("pravel-orm", &["migrations"], false);
    if !DRIVERS.into_iter().any(has_driver) {
        orm.features.insert(0, "sqlite");
    }
    // The test runs on SQLite, whatever the application uses.
    let other_database = !has_driver("sqlite") && DRIVERS.into_iter().any(has_driver);
    let mut validation = need("pravel-validation", &[], false);
    let mut needed = vec![orm];
    let mut schemars = need("schemars", &[], false);
    if normal("pravel-openapi").is_some() {
        validation.features.push("openapi");
        for field in fields {
            if let Some(feature) = field.kind.info().schema_feature
                && !schemars.features.contains(&feature)
            {
                schemars.features.push(feature);
            }
        }
    }
    needed.push(validation);
    needed.push(need("serde", &["derive"], false));
    if !schemars.features.is_empty() {
        needed.push(schemars);
    }
    needed.push(need("serde_json", &[], true));
    needed.push(need("pravel-testing", &[], true));
    needed.push(need("tokio", &["macros", "rt"], true));
    if other_database {
        needed.push(need("pravel-orm", &["sqlite"], true));
    }
    needed
}

/// The types that the generated files import, which a marker of the same name would clash with.
const IMPORTED: [&str; 5] = ["Database", "OrmModule", "OrmOptions", "Repository", "Test"];

/// Chooses the marker: `wanted`, else the only one. `None` when the library has none, and one has to be written.
/// Fails when the choice is not clear or the test could not name it (rules GR6 and GR12).
fn marker(library: &Crate, cwd: &Path, wanted: Option<&str>) -> Result<Option<Marker>, String> {
    let mut markers = databases(library, cwd, wanted)?;
    if markers.is_empty()
        && let Some((file, used)) = used_database(library)
    {
        let file = slashed(file.strip_prefix(cwd).unwrap_or(file));
        return Err(format!(
            "`{file}` uses `OrmModule<{used}>`, but the library declares no database of its own, so a second one \
             would be written beside it. Nothing was changed. Generate in the package that declares `{used}`, or \
             write the files by hand"
        ));
    }
    let count = markers.len();
    let listed = listed(&markers);
    if let Some(wanted) = wanted {
        markers.retain(|one| one.name == wanted || one.path == wanted);
        if markers.is_empty() {
            let known = match count {
                0 => "It has none: leave `--database` out, and one is written".to_owned(),
                _ => format!("The databases: {listed}"),
            };
            return Err(format!(
                "`{wanted}` is no database of this project. Nothing was changed. {known}"
            ));
        }
    }
    let Some(one) = markers.first() else {
        for taken in ["src/database", "src/database.rs"] {
            if cwd.join(taken).symlink_metadata().is_ok() {
                return Err(format!(
                    "`{taken}` exists, but the library declares no database. Nothing was changed. Declare one with \
                     `impl ModuleOptions for MainDb` and `type Options = OrmOptions;`, or move `{taken}` away"
                ));
            }
        }
        return Ok(None);
    };
    if markers.len() > 1 {
        return Err(several(&markers));
    }
    refuse_private(one, "the test")?;
    if IMPORTED.contains(&one.name.as_str()) {
        return Err(format!(
            "`{}` has the name of a type that the generated files use. Nothing was changed. Rename the database",
            one.path
        ));
    }
    Ok(Some(Marker::of(one)))
}

/// Refuses a `Migrator` that the test of the resource cannot name, or that has the name of the database.
fn refuse_for_test(
    library: &Crate,
    marker: Option<&Marker>,
    migrator: Option<&(PathBuf, String)>,
) -> Result<(), String> {
    let Some((_, path)) = migrator else {
        return Ok(());
    };
    let (found, _) = implementations(library, "MigratorTrait");
    let Some(one) = found.iter().find(|one| one.path == *path) else {
        return Ok(());
    };
    refuse_private(one, "the test")?;
    if marker.is_some_and(|marker| marker.name == one.name) {
        return Err(format!(
            "`{}` has the name of the database, and the test imports both. Nothing was changed. Rename one of them",
            one.path
        ));
    }
    Ok(())
}

/// The first `OrmModule<..>` that a struct or an `impl` of the library names: its file and the database.
fn used_database(library: &Crate) -> Option<(&Path, String)> {
    library.modules.iter().find_map(|module| {
        module.items.iter().find_map(|item| {
            let used = orm_module(tokens_of(item)?)?;
            Some((module.file.as_path(), used))
        })
    })
}

/// The name in the first `OrmModule<..>` among the tokens, however deep.
fn orm_module(stream: TokenStream) -> Option<String> {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    for (at, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Group(group) => {
                if let Some(found) = orm_module(group.stream()) {
                    return Some(found);
                }
            }
            TokenTree::Ident(word) if word == "OrmModule" => {
                let mut rest = tokens
                    .iter()
                    .skip(at + 1)
                    .skip_while(|token| matches!(token, TokenTree::Punct(p) if p.as_char() == ':'));
                if matches!(rest.next(), Some(TokenTree::Punct(p)) if p.as_char() == '<') {
                    let path = rest.take_while(
                        |token| !matches!(token, TokenTree::Punct(p) if p.as_char() == '>'),
                    );
                    return path
                        .filter_map(|token| match token {
                            TokenTree::Ident(word) => Some(word.to_string()),
                            _ => None,
                        })
                        .last();
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::fields;

    /// A project in a folder of its own, removed at the end of the test.
    struct Temp(PathBuf);

    impl Temp {
        /// Writes a package `shop` with these dependency tables and files.
        fn new(test: &str, manifest: &str, files: &[(&str, &str)]) -> Self {
            let dir =
                std::env::temp_dir().join(format!("pravel-ground-{}-{test}", std::process::id()));
            fs::remove_dir_all(&dir).ok();
            let temp = Self(dir);
            let package = "[package]\nname = \"shop\"\nversion = \"0.1.0\"\nedition = \"2024\"\n";
            temp.write("Cargo.toml", &format!("{package}\n{manifest}"));
            for (file, text) in files {
                temp.write(file, text);
            }
            temp
        }

        /// Writes a file of the project.
        fn write(&self, file: &str, text: &str) {
            let path = self.0.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, text).unwrap();
        }

        /// Reads the ground for one `decimal` field.
        fn read(&self, database: Option<&str>) -> Result<Ground, String> {
            let fields = fields::parse(&["price:decimal", "at:datetime"]).unwrap();
            Ground::read(&Cargo::from_env(), &self.0, &fields, database)
        }
    }

    impl Drop for Temp {
        /// Removes the folder.
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }

    /// A manifest with everything that the files need.
    const COMPLETE: &str = r#"
[dependencies]
pravel-orm = { version = "0.1", features = ["sqlite", "migrations"] }
pravel-validation = "0.1"
serde = { version = "1", features = ["derive"] }

[dev-dependencies]
serde_json = "1"
pravel-testing = "0.1"
tokio = { version = "1", features = ["macros", "rt"] }
"#;

    /// The start of every refusal for packages.
    const MISSING: &str = "the fields need packages that this project does not have. Nothing was changed. Run this, \
                           then the same command again:\n";

    /// A marker with these words before the struct and this call on its options.
    fn marker_rs(name: &str, visibility: &str, call: &str) -> String {
        format!(
            "{visibility} struct {name};\n\nimpl ModuleOptions for {name} {{\n    type Options = OrmOptions;\n    \
             async fn create((): ()) -> Result<OrmOptions> {{\n        Ok(OrmOptions::new(\"x\"){call})\n    }}\n}}\n"
        )
    }

    /// A `Migrator`.
    const MIGRATOR: &str = "pub struct Migrator;\nimpl MigratorTrait for Migrator {\n    fn migrations() -> \
                            Vec<Box<dyn MigrationTrait>> {\n        vec![]\n    }\n}\n";

    /// GR4: a package with a binary only is refused.
    #[test]
    fn gr4_a_binary_only() {
        let temp = Temp::new("gr4", COMPLETE, &[("src/main.rs", "fn main() {}\n")]);
        let error = temp.read(None).unwrap_err();
        assert!(error.contains("need a library"), "{error}");
    }

    /// GR5: the printed lines name exactly what is missing.
    #[test]
    fn gr5_missing_packages() {
        let lib = [("src/lib.rs", "")];
        let tests = "[dev-dependencies]\npravel-testing = \"0.1\"\ntokio = { version = \"1\", features = [\"full\"] }\n";
        let cases = [
            (
                "none",
                tests.to_owned(),
                "  pravel add pravel-orm pravel-validation serde -F \
                 pravel-orm/sqlite,pravel-orm/migrations,serde/derive\n  pravel add -D serde_json",
            ),
            (
                "one",
                COMPLETE.replace("pravel-validation = \"0.1\"\n", ""),
                "  pravel add pravel-validation",
            ),
            (
                "feature",
                COMPLETE.replace(", \"migrations\"", ""),
                "  pravel add pravel-orm -F pravel-orm/migrations",
            ),
            (
                "driver",
                COMPLETE.replace("\"sqlite\"", "\"postgres\""),
                "  pravel add -D pravel-orm -F pravel-orm/sqlite",
            ),
            (
                "renamed",
                COMPLETE.replace("serde = {", "other = { package = \"serde\","),
                "  pravel add serde -F serde/derive",
            ),
            (
                "openapi",
                COMPLETE.replace(
                    "[dev-dependencies]",
                    "pravel-openapi = \"0.1\"\n\n[dev-dependencies]",
                ),
                "  pravel add pravel-validation schemars -F \
                 pravel-validation/openapi,schemars/rust_decimal1,schemars/chrono04",
            ),
        ];
        for (name, manifest, lines) in cases {
            let temp = Temp::new(&format!("gr5-{name}"), &manifest, &lib);
            let error = temp.read(None).unwrap_err();
            assert_eq!(error, format!("{MISSING}{lines}"), "{name}");
        }
        let empty = Temp::new("gr5-empty", "", &lib);
        let error = empty.read(None).unwrap_err();
        assert!(
            error.ends_with(
                "\n  pravel add -D serde_json pravel-testing tokio -F tokio/macros,tokio/rt"
            ),
            "{error}"
        );
        assert!(!empty.0.join("src/database").exists());
    }

    /// GR5: what a package inherits from its workspace counts.
    #[test]
    fn gr5_inherited_from_a_workspace() {
        let inherited = COMPLETE.replace(
            "pravel-orm = { version = \"0.1\", features = [\"sqlite\", \"migrations\"] }",
            "pravel-orm = { workspace = true, features = [\"migrations\"] }",
        );
        let workspace = "[workspace]\n[workspace.dependencies]\npravel-orm = { version = \"0.1\", features = \
                         [\"sqlite\"] }\n";
        let manifest = format!("{inherited}\n{workspace}");
        let temp = Temp::new("inherited", &manifest, &[("src/lib.rs", "")]);
        let ground = temp.read(None).unwrap();
        assert_eq!(ground.krate, "shop");
        assert!(ground.has_sqlite && !ground.has_openapi);
    }

    /// GR6, GR7: without a database both are to be written; with one, its path and its migrator are found.
    #[test]
    fn gr6_and_gr7_what_is_found() {
        let temp = Temp::new("found", COMPLETE, &[("src/lib.rs", "")]);
        let ground = temp.read(None).unwrap();
        assert_eq!((ground.database, ground.migrator), (None, None));
        assert!(ground.runs_migrator);

        temp.write("src/lib.rs", "pub mod db;\npub mod schema;\n");
        temp.write("src/db.rs", &marker_rs("Main", "pub", ""));
        temp.write("src/schema/mod.rs", MIGRATOR);
        let ground = temp.read(None).unwrap();
        assert_eq!(ground.database.as_deref(), Some("crate::db::Main"));
        let migrator = (
            PathBuf::from("src").join("schema").join("mod.rs"),
            "crate::schema::Migrator".to_owned(),
        );
        assert_eq!(ground.migrator, Some(migrator.clone()));
        assert!(!ground.runs_migrator);

        // The one that the options name is taken among several.
        temp.write("src/lib.rs", "pub mod db;\npub mod schema;\npub mod old;\n");
        temp.write("src/old.rs", MIGRATOR);
        let error = temp.read(None).unwrap_err();
        assert!(
            error.contains("several migrators: crate::old::Migrator, crate::schema::Migrator"),
            "{error}"
        );
        let call = ".migrations::<crate::schema::Migrator>()";
        temp.write("src/db.rs", &marker_rs("Main", "pub", call));
        let ground = temp.read(None).unwrap();
        assert_eq!(ground.migrator, Some(migrator));
        assert!(ground.runs_migrator);

        temp.write(
            "src/db.rs",
            &marker_rs("Main", "pub", ".migrations::<Other>()"),
        );
        let error = temp.read(None).unwrap_err();
        assert!(error.contains("runs the migrations of `Other`"), "{error}");
    }

    /// GR6, GR12: several, private and unknown databases.
    #[test]
    fn gr6_and_gr12_the_choice_of_the_database() {
        let two = format!(
            "{}{}",
            marker_rs("MainDb", "pub", ""),
            marker_rs("Logs", "pub", "")
        );
        let temp = Temp::new("choice", COMPLETE, &[("src/lib.rs", &two)]);
        let error = temp.read(None).unwrap_err();
        assert_eq!(
            error,
            "the project has several databases: Logs, MainDb. Nothing was changed. Choose one with --database Logs"
        );
        let ground = temp.read(Some("MainDb")).unwrap();
        assert_eq!(ground.database.as_deref(), Some("crate::MainDb"));
        let error = temp.read(Some("Nope")).unwrap_err();
        assert!(error.ends_with("The databases: Logs, MainDb"), "{error}");

        temp.write("src/lib.rs", "mod db;\n");
        temp.write("src/db.rs", &marker_rs("MainDb", "pub", ""));
        let error = temp.read(None).unwrap_err();
        assert!(
            error.starts_with("`crate::db::MainDb` is not `pub`"),
            "{error}"
        );

        temp.write("src/lib.rs", "");
        let error = temp.read(Some("MainDb")).unwrap_err();
        assert!(error.contains("It has none"), "{error}");
    }

    /// GR6, GR7: a folder without its declaration and a source that does not parse are refused.
    #[test]
    fn gr6_and_gr7_what_is_not_clear() {
        let temp = Temp::new("unclear", COMPLETE, &[("src/lib.rs", "")]);
        temp.write("src/database/mod.rs", "");
        let error = temp.read(None).unwrap_err();
        assert!(error.starts_with("`src/database` exists"), "{error}");
        fs::remove_dir_all(temp.0.join("src/database")).unwrap();
        temp.write("src/migrations/mod.rs", "");
        let error = temp.read(None).unwrap_err();
        assert!(error.starts_with("`src/migrations` exists"), "{error}");
        temp.write("src/lib.rs", "pub mod broken {\n");
        let error = temp.read(None).unwrap_err();
        assert!(error.contains("`pravel check` tells which"), "{error}");
    }
}
