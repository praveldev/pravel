//! `generate resource` with fields: what the project must have, read before anything is planned (rules GR4 to GR7 and
//! GR12), and the plan of its files (rules GR3, GR8 and GR11).

use std::{
    collections::HashSet,
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::{ImplItem, Item, ItemImpl, Type, Visibility, spanned::Spanned};

use crate::{
    cargo::Cargo,
    commands::{Step, plan_edit, refuse_unusual_mod},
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
    /// Whether the entity needs a schema.
    pub has_openapi: bool,
    /// Whether SQLite is a driver of the application, not only of its tests.
    pub has_sqlite: bool,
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
        check_packages(&package.requirements, fields)?;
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
        Ok(Self {
            krate,
            // A marker that is written here runs the migrator.
            runs_migrator: marker.as_ref().is_none_or(|one| one.at_start),
            names_migrator: marker.as_ref().is_none_or(|one| one.runs.is_some()),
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
    let migrator = match &ground.migrator {
        Some((_, path)) => path.as_str(),
        None => "crate::migrations::Migrator",
    };
    if ground.database.is_none() {
        declare("database", "database")?;
        plan.create(
            "src/database/mod.rs",
            resource_templates::database_rs(migrator, ground.has_sqlite),
        );
        if ground.has_sqlite {
            ignore_database(plan, cwd)?;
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
            let steps = [
                Step::Item(format!("pub mod {migration};")),
                Step::Migration(format!("Box::new({migration}::Migration)")),
            ];
            let folder = module_folder(file);
            let file = slashed(file);
            // The crate root is edited once, with the lines of the command, when these steps work on it.
            if file == "src/lib.rs" && can_apply(cwd, &file, &steps) {
                root.extend(steps);
            } else if !plan_edit(plan, cwd, &file, &steps) {
                unlisted = Some(file);
            }
            folder
        }
    };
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
            "`{marker}` does not run its migrations at the start. Run `pravel migration:run` to create the table."
        ),
        (None, false, false) => format!(
            "note: nothing runs the migrations of `{marker}` yet. Add `.migrations::<{migrator}>()` to its `OrmOptions`"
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

/// Refuses when `src/lib.rs` has a `mod` or an item of the name `module` that would keep the new folder of the new
/// `what` from being compiled.
fn refuse_mod(cwd: &Path, module: &str, what: &str) -> Result<(), String> {
    refuse_unusual_mod(cwd, "src/lib.rs", module, what).map_err(|_| {
        format!(
            "`src/lib.rs` has a `{module}` that is not the folder `src/{module}`, so the new {what} would not be \
             compiled. Nothing was changed. Rename it, or write `pub mod {module};`"
        )
    })
}

/// Tells whether every step can be applied to `file`.
fn can_apply(cwd: &Path, file: &str, steps: &[Step]) -> bool {
    std::fs::read_to_string(cwd.join(file)).is_ok_and(|text| {
        steps
            .iter()
            .try_fold(text, |text, step| step.apply(&text))
            .is_ok()
    })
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

/// The folder in which `mod name;` of `file` looks for the module.
fn module_folder(file: &Path) -> PathBuf {
    let parent = file.parent().unwrap_or(Path::new(""));
    match file.file_name().and_then(|name| name.to_str()) {
        Some("mod.rs" | "lib.rs" | "main.rs") => parent.to_owned(),
        _ => file.with_extension(""),
    }
}

/// A relative path with `/` between its parts, as the command prints it.
fn slashed(path: &Path) -> String {
    let parts: Vec<_> = path.iter().map(|part| part.to_string_lossy()).collect();
    parts.join("/")
}

/// The time of `now` in UTC as `20261230_101500`, which names a migration.
fn stamp(now: SystemTime) -> String {
    let seconds = now
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs());
    let (days, seconds) = (seconds / 86_400, seconds % 86_400);
    // The date of a day since 1970 in the Gregorian calendar, counted in eras of 400 years that begin on 1 March.
    let days = days + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let of_year = day - (365 * year + year / 4 - year / 100);
    // Months from March.
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}_{:02}{:02}{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// A package that the files need, with its features.
struct Need {
    /// The name of the package.
    package: &'static str,
    /// The features it must have.
    features: Vec<&'static str>,
    /// Whether only the test needs it.
    is_dev: bool,
}

/// The drivers of `pravel-orm`.
const DRIVERS: [&str; 3] = ["sqlite", "postgres", "mysql"];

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

/// Refuses when the manifest lacks a package or a feature, with the commands that add what is missing (rule GR5).
fn check_packages(present: &[Requirement], fields: &[Field]) -> Result<(), String> {
    let needed = needs(present, fields);
    let mut lines = Vec::new();
    for (is_dev, command) in [(false, "pravel add"), (true, "pravel add -D")] {
        let mut packages = Vec::new();
        let mut features = Vec::new();
        for need in needed.iter().filter(|need| need.is_dev == is_dev) {
            // A test can use what the application has.
            let found: Vec<&Requirement> = present
                .iter()
                .filter(|one| one.name == need.package && (is_dev || !one.is_dev))
                .collect();
            let on = |wanted: &str| {
                let implied: &[&str] = match (need.package, wanted) {
                    ("tokio", "macros") => &["macros", "full"],
                    ("tokio", "rt") => &["rt", "rt-multi-thread", "full"],
                    _ => &[],
                };
                found
                    .iter()
                    .flat_map(|one| &one.features)
                    .any(|have| have == wanted || implied.contains(&have.as_str()))
            };
            let missing: Vec<String> = need
                .features
                .iter()
                .filter(|wanted| !on(wanted))
                .map(|feature| format!("{}/{feature}", need.package))
                .collect();
            if found.is_empty() || !missing.is_empty() {
                packages.push(need.package);
                features.extend(missing);
            }
        }
        if !packages.is_empty() {
            let features = match features.is_empty() {
                true => String::new(),
                false => format!(" -F {}", features.join(",")),
            };
            lines.push(format!("  {command} {}{features}", packages.join(" ")));
        }
    }
    if lines.is_empty() {
        return Ok(());
    }
    Err(format!(
        "the fields need packages that this project does not have. Nothing was changed. Run this, then the same \
         command again:\n{}",
        lines.join("\n")
    ))
}

/// A type of the library that a trait is implemented for.
struct Implemented<'a> {
    /// The name of the type.
    name: String,
    /// Its path, `crate::database::MainDb`.
    path: String,
    /// Whether it and every `mod` above it are `pub`.
    is_public: bool,
    /// The file of the first `impl` block.
    file: &'a Path,
    /// The `impl` blocks: several are alternatives under `#[cfg]`.
    blocks: Vec<&'a ItemImpl>,
}

/// An `impl` whose type is no plain struct or enum of the library.
struct Unknown<'a> {
    /// The type as it is named.
    name: String,
    /// The file of the block.
    file: &'a Path,
    /// The block.
    block: &'a ItemImpl,
}

/// The types of the library with an `impl` of the trait `name`, in the order of their paths, and the blocks whose type
/// is not found.
fn implementations<'a>(library: &'a Crate, name: &str) -> (Vec<Implemented<'a>>, Vec<Unknown<'a>>) {
    let mut found: Vec<Implemented> = Vec::new();
    let mut unknown = Vec::new();
    for (index, module) in library.modules.iter().enumerate() {
        for item in &module.items {
            let Item::Impl(block) = item else { continue };
            let is_of_trait = block.trait_.as_ref().is_some_and(|(_, path, _)| {
                path.segments.last().is_some_and(|last| last.ident == name)
            });
            if !is_of_trait {
                continue;
            }
            let last = match &*block.self_ty {
                Type::Path(of) => of.path.segments.last(),
                _ => None,
            };
            let plain = last.filter(|last| last.arguments.is_none());
            // The type is beside the block, or in the only other place that declares the name.
            let declared = |at: usize, wanted: &syn::Ident| {
                let items = &library.modules.get(at)?.items;
                items.iter().find_map(|item| {
                    let (ident, visibility) = match item {
                        Item::Struct(one) => (&one.ident, &one.vis),
                        Item::Enum(one) => (&one.ident, &one.vis),
                        _ => return None,
                    };
                    (ident == wanted).then_some((at, matches!(visibility, Visibility::Public(_))))
                })
            };
            let place = plain.and_then(|last| {
                let beside = declared(index, &last.ident);
                let (at, is_pub) = beside.or_else(|| {
                    (0..library.modules.len()).find_map(|at| declared(at, &last.ident))
                })?;
                Some((library.modules.get(at)?, is_pub, last.ident.to_string()))
            });
            let Some((home, is_pub, type_name)) = place else {
                unknown.push(Unknown {
                    name: last.map_or_else(|| "..".to_owned(), |last| last.ident.to_string()),
                    file: &module.file,
                    block,
                });
                continue;
            };
            let path = path_of(library, home.parent, &home.name, &type_name);
            match found.iter_mut().find(|one| one.path == path) {
                Some(one) => one.blocks.push(block),
                None => found.push(Implemented {
                    name: type_name,
                    path,
                    is_public: is_pub && home.is_public,
                    file: &module.file,
                    blocks: vec![block],
                }),
            }
        }
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    (found, unknown)
}

/// Refuses an `impl` of the trait `of` whose type pravel cannot name: a second database or migrator would be written
/// beside it.
fn refuse_unknown(unknown: &[Unknown], cwd: &Path, of: &str) -> Result<(), String> {
    let Some(one) = unknown.first() else {
        return Ok(());
    };
    let file = slashed(one.file.strip_prefix(cwd).unwrap_or(one.file));
    Err(format!(
        "`{file}` has `impl {of} for {}`, but pravel finds no plain struct or enum of that name in the library. \
         Nothing was changed. Declare it there as a `pub struct` without generics, or write the files by hand",
        one.name
    ))
}

/// The path from the crate root to `item` in the module `name`, whose parent is `parent`.
fn path_of(library: &Crate, mut parent: Option<usize>, name: &str, item: &str) -> String {
    let mut names = vec![item];
    let mut name = name;
    while let Some(above) = parent.and_then(|at| library.modules.get(at)) {
        names.push(name);
        (name, parent) = (&above.name, above.parent);
    }
    names.push("crate");
    names.reverse();
    names.join("::")
}

/// The marker of the database that the files use.
struct Marker {
    /// Its path.
    path: String,
    /// Its name.
    name: String,
    /// The segments of the type that its options name last in `.migrations::<..>()` or `.migrator::<..>()`.
    runs: Option<Vec<String>>,
    /// Whether they run it at the start.
    at_start: bool,
}

/// The types that the generated files import, which a marker of the same name would clash with.
const IMPORTED: [&str; 5] = ["Database", "OrmModule", "OrmOptions", "Repository", "Test"];

/// Chooses the marker: `wanted`, else the only one. `None` when the library has none, and one has to be written.
/// Fails when the choice is not clear or the test could not name it (rules GR6 and GR12).
fn marker(library: &Crate, cwd: &Path, wanted: Option<&str>) -> Result<Option<Marker>, String> {
    let is_options = |block: &ItemImpl| {
        block.items.iter().any(|item| {
            matches!(item, ImplItem::Type(one) if one.ident == "Options" && matches!(&one.ty, Type::Path(path)
                if path.path.segments.last().is_some_and(|last| last.ident == "OrmOptions")))
        })
    };
    let (mut markers, mut unknown) = implementations(library, "ModuleOptions");
    markers.retain(|one| one.blocks.iter().any(|block| is_options(block)));
    unknown.retain(|one| is_options(one.block));
    // A database that the user named and that is known settles the choice.
    let is_named =
        |one: &Implemented| wanted.is_some_and(|wanted| one.name == wanted || one.path == wanted);
    if !markers.iter().any(is_named) {
        refuse_unknown(&unknown, cwd, "ModuleOptions")?;
    }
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
    let listed: Vec<String> = markers
        .iter()
        .map(|one| {
            let same = markers.iter().filter(|other| other.name == one.name);
            match same.count() {
                1 => one.name.clone(),
                _ => one.path.clone(),
            }
        })
        .collect();
    let listed = listed.join(", ");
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
        let first = listed.split(", ").next().unwrap_or_default();
        return Err(format!(
            "the project has several databases: {listed}. Nothing was changed. Choose one with --database {first}"
        ));
    }
    refuse_private(one)?;
    if IMPORTED.contains(&one.name.as_str()) {
        return Err(format!(
            "`{}` has the name of a type that the generated files use. Nothing was changed. Rename the database",
            one.path
        ));
    }
    let mut calls = Vec::new();
    for block in &one.blocks {
        if let Some(stream) = tokens_of(block) {
            migrator_calls(stream, &mut calls);
        }
    }
    Ok(Some(Marker {
        path: one.path.clone(),
        name: one.name.clone(),
        at_start: calls.iter().any(|(at_start, _)| *at_start),
        runs: calls.pop().map(|(_, path)| path),
    }))
}

/// The tokens of an item as its file writes them.
fn tokens_of(item: &impl Spanned) -> Option<TokenStream> {
    item.span().source_text()?.parse().ok()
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

/// Refuses a struct that the test of the resource cannot name.
fn refuse_private(one: &Implemented) -> Result<(), String> {
    match one.is_public {
        true => Ok(()),
        false => Err(format!(
            "`{}` is not `pub` up to the root of the library, so the test cannot name it. Nothing was changed. Write \
             `pub` before the struct and before each `mod` above it",
            one.path
        )),
    }
}

/// Collects each `.migrations::<..>` and `.migrator::<..>` among the tokens, however deep, in the order they are
/// written: whether it runs at the start, and the segments of the type.
fn migrator_calls(stream: TokenStream, found: &mut Vec<(bool, Vec<String>)>) {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    for (at, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Group(group) if group.delimiter() != Delimiter::None => {
                migrator_calls(group.stream(), found);
            }
            TokenTree::Punct(dot) if dot.as_char() == '.' => {
                let mut rest = tokens.iter().skip(at + 1);
                let at_start = match rest.next() {
                    Some(TokenTree::Ident(name)) if name == "migrations" => true,
                    Some(TokenTree::Ident(name)) if name == "migrator" => false,
                    _ => continue,
                };
                let turbofish: String = rest.by_ref().take(3).map(ToString::to_string).collect();
                if turbofish == "::<" {
                    let path = rest
                        .take_while(
                            |token| !matches!(token, TokenTree::Punct(p) if p.as_char() == '>'),
                        )
                        .filter_map(|token| match token {
                            TokenTree::Ident(name) => Some(name.to_string()),
                            _ => None,
                        })
                        .collect();
                    found.push((at_start, path));
                }
            }
            _ => {}
        }
    }
}

/// Chooses the `Migrator`: the one that the options of the marker run, else the only one of the library. `None` when the
/// library has none, and one has to be written. Returns its file relative to `cwd`, and its path (rule GR7).
fn migrator(
    library: &Crate,
    cwd: &Path,
    marker: Option<&Marker>,
) -> Result<Option<(PathBuf, String)>, String> {
    let (mut found, unknown) = implementations(library, "MigratorTrait");
    // The one that the database names is settled; anything else has to be seen whole.
    let is_named = marker.and_then(|one| one.runs.as_ref()?.last());
    if !found.iter().any(|one| Some(&one.name) == is_named) {
        refuse_unknown(&unknown, cwd, "MigratorTrait")?;
    }
    if let Some(marker) = marker
        && let Some(written) = &marker.runs
        && let Some((name, above)) = written.split_last()
    {
        found.retain(|one| one.name == *name);
        if found.len() > 1 {
            // Several of the name: the path that the options write has to tell which.
            let above: String = above
                .iter()
                .filter(|part| !matches!(part.as_str(), "crate" | "self" | "super"))
                .map(|part| format!("::{part}"))
                .collect();
            let end = format!("{above}::{name}");
            found.retain(|one| one.path.ends_with(&end));
        }
        if found.len() != 1 {
            return Err(format!(
                "`{}` runs the migrations of `{name}`, but the library has not exactly one `impl MigratorTrait` that \
                 this names. Nothing was changed. Write its full path there, `crate::..::{name}`",
                marker.name
            ));
        }
    }
    let Some(one) = found.first() else {
        for taken in ["src/migrations", "src/migrations.rs"] {
            if cwd.join(taken).symlink_metadata().is_ok() {
                return Err(format!(
                    "`{taken}` exists, but the library declares no `impl MigratorTrait`. Nothing was changed. Write \
                     one there, or move `{taken}` away"
                ));
            }
        }
        return Ok(None);
    };
    if found.len() > 1 {
        let paths: Vec<&str> = found.iter().map(|one| one.path.as_str()).collect();
        return Err(format!(
            "the library has several migrators: {}. Nothing was changed. Name one in `.migrations::<..>()` of the \
             options of the database",
            paths.join(", ")
        ));
    }
    refuse_private(one)?;
    if marker.is_some_and(|marker| marker.name == one.name) {
        return Err(format!(
            "`{}` has the name of the database, and the test imports both. Nothing was changed. Rename one of them",
            one.path
        ));
    }
    let file = one
        .file
        .strip_prefix(cwd)
        .ok()
        .filter(|file| file.components().all(|part| matches!(part, Component::Normal(_))))
        .ok_or_else(|| {
            format!(
                "`{}` is in a file outside this package, which pravel does not change. Nothing was changed",
                one.path
            )
        })?;
    Ok(Some((file.to_owned(), one.path.clone())))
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

    /// The name of a migration has the time in UTC.
    #[test]
    fn the_time_of_a_migration() {
        for (seconds, expected) in [
            (0, "19700101_000000"),
            (951_782_400, "20000229_000000"),
            (1_798_625_700, "20261230_101500"),
            (4_107_542_399, "21000228_235959"),
        ] {
            let time = UNIX_EPOCH + std::time::Duration::from_secs(seconds);
            assert_eq!(stamp(time), expected);
        }
    }

    /// GR8: the folder of the migration is the one that `mod` of the file of the migrator looks into.
    #[test]
    fn the_folder_of_a_migration() {
        for (file, folder) in [
            ("src/migrations/mod.rs", "src/migrations"),
            ("src/schema.rs", "src/schema"),
            ("src/lib.rs", "src"),
        ] {
            assert_eq!(slashed(&module_folder(Path::new(file))), folder);
        }
    }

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
