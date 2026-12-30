//! The commands: they parse arguments, build a [`Plan`], apply it and report.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::SystemTime,
};

use crate::{
    agents,
    cargo::Cargo,
    edit,
    fields::{self, Field},
    names::Name,
    orm::{self, OrmCommand},
    plan::{Plan, shown},
    resource::{self, Ground},
    task::Verb,
    templates, tool,
    tool::folder,
    workspace,
};

/// The usage text, printed by `--help` and after a mistake in the arguments.
const USAGE: &str = "\
Usage:
  pravel new <name> [--pravel <dir>]    create an application in ./<name>
  pravel generate module <name>         alias: g mo
  pravel generate controller <name>     alias: g co
  pravel generate service <name>        alias: g s
  pravel generate provider <name> <feature>   alias: g pr
  pravel generate guard <name> <feature>      alias: g gu
  pravel generate resource <name> [field:type..] [--database <marker>]   alias: g res
  pravel migration:create <name>        write an empty migration and register it
  pravel migration:run|revert|show      run, take back or list the migrations
  pravel migration:generate <name>      write the migration for what the entities have and the tables lack
  pravel schema:log|sync|drop           print, or make, the changes of the tables without migrations
  pravel query <sql>                    run one statement that only reads (SQLite), print the rows
  pravel start [app]                    build and run (cargo run); --watch restarts on changes
  pravel build [app]                    build (cargo build)
  pravel build desktop [app]            installers of an application with a window (cargo tauri build)
  pravel test [app]                     run the tests (cargo test)
  pravel lint                           clippy on the workspace, warnings are errors
  pravel format [--check]               rustfmt on the workspace
  pravel check [--json]                 format, lint and tests in one run; changes nothing
  pravel info [app] [--json]            the modules, classes and routes of an application
  pravel add <package>...               add dependencies (cargo add)
  pravel add app                        put the application into a desktop window (pravel-app)
  pravel remove <package>...            remove dependencies (cargo remove)
  pravel update --skills [name]...      the skills for AI assistants, for the versions in use
  pravel <command> --help               options of a command
  pravel --help | --version

A field of a resource is name:type, with :unique or :optional behind it.
Types: string, text, i32, i64, f64, bool, date, datetime, uuid, decimal, json
";

/// Why a command did not succeed.
#[derive(Debug, PartialEq, Eq)]
pub enum Failure {
    /// The arguments are wrong: exit code 2, with the usage text.
    Usage(String),
    /// The arguments of a command that runs Cargo are wrong: exit code 2, with the help of that command.
    Help(String, &'static str),
    /// The command cannot be carried out: exit code 1.
    Error(String),
}

impl From<String> for Failure {
    /// Treats a message as a failure of the command.
    fn from(message: String) -> Self {
        Self::Error(message)
    }
}

/// What `generate` creates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    /// A module with its folder.
    Module,
    /// A controller in an existing module.
    Controller,
    /// A service in an existing module.
    Service,
    /// A provider with a name of its own in an existing module.
    Provider,
    /// A guard in the folder of an existing feature.
    Guard,
    /// A module with its folder, a controller and a service.
    Resource,
}

impl Kind {
    /// Reads the name or the alias of a generator.
    fn parse(word: &str) -> Option<Self> {
        match word {
            "module" | "mo" => Some(Self::Module),
            "controller" | "co" => Some(Self::Controller),
            "service" | "s" => Some(Self::Service),
            "provider" | "pr" => Some(Self::Provider),
            "guard" | "gu" => Some(Self::Guard),
            "resource" | "res" => Some(Self::Resource),
            _ => None,
        }
    }

    /// The name of the generator, written out.
    fn word(self) -> &'static str {
        match self {
            Self::Module => "module",
            Self::Controller => "controller",
            Self::Service => "service",
            Self::Provider => "provider",
            Self::Guard => "guard",
            Self::Resource => "resource",
        }
    }

    /// Whether the command takes the feature folder to put the file into, after the name (rule CG7).
    fn takes_feature(self) -> bool {
        matches!(self, Self::Provider | Self::Guard)
    }
}

/// Runs the command in `args` (without the program name) with `cwd` as the current folder. Results go to `out`,
/// errors to `err`. Returns the exit code: 0 for success, 1 for a failure, 2 for wrong usage.
pub fn run(args: &[String], cwd: &Path, out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    match dispatch(args, cwd, out, err) {
        Ok(code) => code,
        Err(Failure::Help(message, help)) => {
            writeln!(err, "error: {message}\n\n{help}").ok();
            2
        }
        Err(Failure::Error(message)) => {
            writeln!(err, "error: {message}").ok();
            1
        }
        Err(Failure::Usage(message)) => {
            writeln!(err, "error: {message}\n\n{USAGE}").ok();
            2
        }
    }
}

/// Chooses the command from the arguments.
fn dispatch(
    args: &[String],
    cwd: &Path,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<u8, Failure> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    match args.as_slice() {
        [] => Err(Failure::Usage("no command given".to_owned())),
        ["--help" | "-h"] => {
            write!(out, "{USAGE}").ok();
            Ok(0)
        }
        ["--version" | "-V"] => {
            writeln!(out, "pravel {}", env!("CARGO_PKG_VERSION")).ok();
            Ok(0)
        }
        ["new", rest @ ..] => new_command(rest, cwd, out).map(|()| 0),
        ["generate" | "g", rest @ ..] => generate_command(rest, cwd, out).map(|()| 0),
        [word, rest @ ..] if OrmCommand::parse(word).is_some() => {
            let command = OrmCommand::parse(word)
                .ok_or_else(|| Failure::Usage(format!("unknown command `{word}`")))?;
            orm::run(command, rest, &Cargo::from_env(), cwd, out, err)
        }
        ["migration", rest @ ..] => Err(Failure::Usage(migration_hint(rest))),
        [word, rest @ ..] if Verb::parse(word).is_some() => {
            let verb = Verb::parse(word)
                .ok_or_else(|| Failure::Usage(format!("unknown command `{word}`")))?;
            tool::command(verb, rest, cwd, out, err)
        }
        [other, ..] => Err(Failure::Usage(format!("unknown command `{other}`"))),
    }
}

/// Says what to write in place of `migration <word>`: the commands have a colon.
fn migration_hint(rest: &[&str]) -> String {
    let meant = rest
        .first()
        .map(|word| format!("migration:{word}"))
        .filter(|meant| OrmCommand::parse(meant).is_some());
    let meant = meant.unwrap_or_else(|| "migration:run".to_owned());
    format!("unknown command `migration`. Did you mean `{meant}`?")
}

/// Reads the arguments of `new`: a name and optionally `--pravel <dir>`.
fn new_command(args: &[&str], cwd: &Path, out: &mut dyn Write) -> Result<(), Failure> {
    let mut name = None;
    let mut pravel = None;
    let mut rest = args.iter();
    while let Some(&argument) = rest.next() {
        if argument == "--pravel" {
            let Some(&dir) = rest.next() else {
                return Err(Failure::Usage("`--pravel` needs a folder".to_owned()));
            };
            if pravel.replace(dir).is_some() {
                return Err(Failure::Usage("`--pravel` was given twice".to_owned()));
            }
        } else if argument.starts_with("--") {
            return Err(Failure::Usage(format!("unknown option `{argument}`")));
        } else if name.replace(argument).is_some() {
            return Err(Failure::Usage(format!("unexpected argument `{argument}`")));
        }
    }
    let name = name.ok_or_else(|| Failure::Usage("`new` needs a name".to_owned()))?;
    new_application(name, pravel, cwd, out)
}

/// Reads the arguments of `generate`: a kind, a name and, for a provider and a guard, a feature (rule CG7).
fn generate_command(args: &[&str], cwd: &Path, out: &mut dyn Write) -> Result<(), Failure> {
    let Some((&word, names)) = args.split_first() else {
        return Err(Failure::Usage(
            "`generate` needs module, controller, service, provider, guard or resource".to_owned(),
        ));
    };
    let kind =
        Kind::parse(word).ok_or_else(|| Failure::Usage(format!("unknown generator `{word}`")))?;
    if kind == Kind::Resource {
        return resource_command(names, cwd, out);
    }
    let (name, feature, extra) = match names {
        [] => return Err(Failure::Usage("`generate` needs a name".to_owned())),
        [name, rest @ ..] if !kind.takes_feature() => (*name, None, rest.first()),
        [_] => {
            let word = kind.word();
            return Err(Failure::Usage(format!(
                "`generate {word}` needs the feature to put it into: pravel generate {word} <name> <feature>"
            )));
        }
        [name, feature, rest @ ..] => (*name, Some(*feature), rest.first()),
    };
    if let Some(extra) = extra {
        return Err(Failure::Usage(format!("unexpected argument `{extra}`")));
    }
    generate(kind, name, feature, None, cwd, out)
}

/// The fields of a resource and the marker that `--database` names.
type With<'a> = (&'a [Field], Option<&'a str>);

/// Reads the arguments of `generate resource`: a name, fields and optionally `--database <marker>`.
fn resource_command(args: &[&str], cwd: &Path, out: &mut dyn Write) -> Result<(), Failure> {
    let mut words = Vec::new();
    let mut database = None;
    let mut rest = args.iter();
    while let Some(&argument) = rest.next() {
        let inline = argument.strip_prefix("--database=");
        if argument == "--database" || inline.is_some() {
            let marker = inline.or_else(|| rest.next().copied());
            let Some(marker) = marker.filter(|marker| !marker.is_empty()) else {
                return Err(Failure::Usage("`--database` needs a name".to_owned()));
            };
            if database.replace(marker).is_some() {
                return Err(Failure::Usage("`--database` was given twice".to_owned()));
            }
        } else if argument.starts_with("--") {
            return Err(Failure::Usage(format!("unknown option `{argument}`")));
        } else {
            words.push(argument);
        }
    }
    let Some((name, fields)) = words.split_first() else {
        return Err(Failure::Usage("`generate` needs a name".to_owned()));
    };
    let fields = fields::parse(fields)?;
    if fields.is_empty() && database.is_some() {
        return Err(Failure::Error(
            "`--database` says where the table of the fields is. Give the resource fields, or leave it out".to_owned(),
        ));
    }
    let with = (!fields.is_empty()).then_some((fields.as_slice(), database));
    generate(Kind::Resource, name, None, with, cwd, out)
}

/// Where the dependencies on pravel come from (rule CP1).
enum PravelSource {
    /// A copy of the repository, as an absolute path.
    Repository(PathBuf),
    /// The repository on GitHub.
    Git,
    /// The crates of the version of this tool.
    Version,
}

/// Chooses the source for a tool that was built in `built_from`. A checkout that Cargo made for `cargo install --git`
/// stands for the repository on GitHub: Cargo may delete it, and the extension crates take `pravel` from GitHub too.
fn source_of(built_from: &Path) -> PravelSource {
    let parts: Vec<_> = built_from.iter().collect();
    if parts
        .windows(2)
        .any(|pair| *pair == ["git", "checkouts"].map(std::ffi::OsStr::new))
    {
        return PravelSource::Git;
    }
    repository(built_from).map_or(PravelSource::Version, PravelSource::Repository)
}

/// Chooses where pravel comes from: `--pravel <dir>`, the source this tool was built from, or its version.
/// Fails when `--pravel` names a folder that is no copy of the repository, or when the path cannot be written in a
/// TOML literal string (rule CP2).
fn pravel_source(option: Option<&str>, cwd: &Path) -> Result<PravelSource, String> {
    let source = match option {
        Some(dir) => {
            let found = repository(&cwd.join(dir)).ok_or_else(|| {
                format!("`{dir}` is not a copy of the pravel repository: `crates/pravel/Cargo.toml` is missing there")
            })?;
            PravelSource::Repository(found)
        }
        None => {
            let built_from = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
            source_of(&built_from)
        }
    };
    if let PravelSource::Repository(dir) = &source {
        let Some(text) = dir.to_str() else {
            return Err(format!("the path `{}` is not valid UTF-8", dir.display()));
        };
        if text.contains('\'') || text.contains('\n') {
            return Err(format!(
                "the path `{text}` contains a quote or a line break. Use a copy of pravel elsewhere"
            ));
        }
    }
    Ok(source)
}

/// Returns the absolute path of an existing folder, with links resolved, as a manifest can hold it. Windows puts `\\?\`
/// before such a path; it is taken away before a drive letter. Fails when the folder does not exist.
pub(crate) fn absolute(dir: &Path) -> std::io::Result<PathBuf> {
    let real = fs::canonicalize(dir)?;
    let plain = real
        .to_str()
        .and_then(|text| text.strip_prefix(r"\\?\"))
        .filter(|text| text.as_bytes().get(1) == Some(&b':'));
    Ok(plain.map(PathBuf::from).unwrap_or(real))
}

/// Returns the absolute folder of a repository copy when it contains `crates/pravel/Cargo.toml`.
fn repository(dir: &Path) -> Option<PathBuf> {
    if !dir
        .join("crates")
        .join(folder("pravel"))
        .join("Cargo.toml")
        .is_file()
    {
        return None;
    }
    absolute(dir).ok()
}

/// Creates the application `name` in `./<name>` (`nest new`).
fn new_application(
    text: &str,
    pravel: Option<&str>,
    cwd: &Path,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let name = Name::parse_package(text)?;
    let package = if text.chars().any(|c| c.is_ascii_uppercase()) {
        name.kebab()
    } else {
        text.to_owned()
    };
    let krate = package.replace('-', "_");
    let source = pravel_source(pravel, cwd)?;
    let target = cwd.join(&package);
    check_empty_target(&target, &package)?;
    let (pravel_value, testing_value) = match &source {
        PravelSource::Repository(dir) => {
            let path = |krate: &str| {
                format!(
                    "{{ path = '{}' }}",
                    dir.join("crates").join(folder(krate)).display()
                )
            };
            (path("pravel"), path("pravel-testing"))
        }
        PravelSource::Git => {
            let git = format!("{{ git = \"{}\" }}", env!("CARGO_PKG_REPOSITORY"));
            (git.clone(), git)
        }
        PravelSource::Version => {
            let version = format!("\"{}\"", env!("CARGO_PKG_VERSION"));
            (version.clone(), version)
        }
    };
    let mut plan = Plan::default();
    plan.create(
        "Cargo.toml",
        templates::cargo_toml(&package, &pravel_value, &testing_value),
    );
    plan.create(".gitignore", templates::gitignore());
    plan.create(".vscode/settings.json", templates::vscode_settings());
    plan.create("src/main.rs", templates::main_rs(&krate));
    plan.create("src/lib.rs", templates::lib_rs());
    plan.create("src/app_module.rs", templates::app_module_rs());
    plan.create("src/app_controller.rs", templates::app_controller_rs());
    plan.create("src/app_service.rs", templates::app_service_rs());
    plan.create("tests/app.rs", templates::app_test_rs(&krate));
    agents::create(&mut plan);
    plan.apply(&target)?;
    for (path, _) in plan.creates() {
        writeln!(out, "created  {package}/{}", shown(path)).ok();
    }
    match &source {
        PravelSource::Repository(dir) => {
            writeln!(
                out,
                "uses pravel from `{}`: this path is valid on this machine only",
                dir.display()
            )
            .ok();
        }
        PravelSource::Git => {
            writeln!(out, "uses pravel from {}", env!("CARGO_PKG_REPOSITORY")).ok();
        }
        PravelSource::Version => {
            writeln!(
                out,
                "uses pravel {} from crates.io",
                env!("CARGO_PKG_VERSION")
            )
            .ok();
        }
    }
    if let Some(note) = workspace::outside(&target) {
        writeln!(out, "note: {note}").ok();
    }
    writeln!(
        out,
        "`Cargo.toml`, `Cargo.lock` and `target` are hidden in VS Code; `.vscode/settings.json` shows them again"
    )
    .ok();
    writeln!(
        out,
        "\nNext steps:\n  cd {package}\n  pravel start\n  pravel test"
    )
    .ok();
    Ok(())
}

/// Accepts a folder that does not exist or is empty (rule CP3). Fails without touching anything otherwise.
fn check_empty_target(target: &Path, package: &str) -> Result<(), String> {
    if target.symlink_metadata().is_err() {
        return Ok(());
    }
    if !target.is_dir() {
        return Err(format!(
            "`{package}` already exists and is not a folder. Nothing was changed"
        ));
    }
    let mut entries =
        fs::read_dir(target).map_err(|error| format!("cannot read `{package}`: {error}"))?;
    if entries.next().is_some() {
        return Err(format!(
            "`{package}` already exists and is not empty. Nothing was changed"
        ));
    }
    Ok(())
}

/// One change to a source file, as it is applied and as it is told to the user when it cannot be applied.
#[derive(Debug)]
pub(crate) enum Step {
    /// A `use` or `mod` line.
    Item(String),
    /// An entry at the end of the list of `fn migrations()`.
    Migration(String),
    /// A call behind `OrmOptions::new(..)` of a database.
    OrmOption {
        /// The name of its marker.
        marker: String,
        /// The call, such as `.migrations::<crate::migrations::Migrator>()`.
        call: String,
    },
    /// An entity in the list of entities of a database.
    Entity {
        /// The name of its marker.
        marker: String,
        /// The path of the entity.
        path: String,
    },
    /// An entry in the list `key` of the `#[module]`.
    Entry {
        /// `imports`, `controllers` or `providers`.
        key: &'static str,
        /// The class to list.
        class: String,
    },
}

impl Step {
    /// The text the user would have to add by hand.
    fn text(&self) -> String {
        match self {
            Self::Item(line) => line.clone(),
            Self::Migration(entry) => format!("{entry} in the list of `fn migrations()`"),
            Self::OrmOption { marker, call } => {
                format!("{call} behind `OrmOptions::new(..)` of `{marker}`")
            }
            Self::Entity { marker, path } => {
                format!("`.register({path})` in `.entities(..)` of the `OrmOptions` of `{marker}`")
            }
            Self::Entry { key, class } => format!("{key} = [{class}]"),
        }
    }

    /// Applies the step to `source` (rule CG3).
    pub(crate) fn apply(&self, source: &str) -> Result<String, String> {
        match self {
            Self::Item(line) => edit::add_item(source, line),
            Self::Migration(entry) => edit::add_migration(source, entry),
            Self::OrmOption { marker, call } => edit::add_orm_option(source, marker, call),
            Self::Entity { marker, path } => edit::add_entity(source, marker, path),
            Self::Entry { key, class } => edit::add_to_module(source, key, class),
        }
    }
}

/// Plans the steps for one existing file below `root`. All of them are applied in memory; when one fails the file is
/// left alone and a note lists what to add (rule CG4). Returns whether the file is now as wanted.
pub(crate) fn plan_edit(plan: &mut Plan, root: &Path, file: &str, steps: &[Step]) -> bool {
    let attempt = fs::read_to_string(root.join(file))
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => "does not exist".to_owned(),
            std::io::ErrorKind::InvalidData => "is not valid UTF-8".to_owned(),
            _ => format!("cannot be read ({error})"),
        })
        .and_then(|original| {
            let edited = steps
                .iter()
                .try_fold(original.clone(), |text, step| step.apply(&text))?;
            Ok((original, edited))
        });
    match attempt {
        Ok((original, edited)) => {
            if edited != original {
                plan.edit(file, edited);
            }
            true
        }
        Err(reason) => {
            let lines: Vec<String> = steps
                .iter()
                .map(|step| format!("    {}", step.text()))
                .collect();
            plan.note(format!(
                "not changed: {file} {reason}. Add this yourself:\n{}",
                lines.join("\n")
            ));
            false
        }
    }
}

/// Like [`plan_edit`], for a file that only works when `needs` was edited: when it was not, the file is left alone
/// and the note says so.
pub(crate) fn plan_dependent_edit(
    plan: &mut Plan,
    root: &Path,
    file: &str,
    steps: &[Step],
    needs: (&str, bool),
) {
    if needs.1 {
        plan_edit(plan, root, file, steps);
        return;
    }
    let lines: Vec<String> = steps
        .iter()
        .map(|step| format!("    {}", step.text()))
        .collect();
    plan.note(format!(
        "not changed: {file} depends on {}, which was not changed. Add this yourself:\n{}",
        needs.0,
        lines.join("\n")
    ));
}

/// Refuses to generate `class` when `file` declares a type of that name, or imports that name from another path than
/// `import`, the path of the `use` that the command adds (rule CG6): the new `use` would clash with it, or the entry
/// would name another class, and the project would not do what the command says. A file that is missing or unreadable
/// is left to [`plan_edit`], which says what to add.
pub(crate) fn refuse_clash(
    cwd: &Path,
    file: &str,
    class: &str,
    import: &str,
    what: &str,
) -> Result<(), Failure> {
    let Ok(text) = fs::read_to_string(cwd.join(file)) else {
        return Ok(());
    };
    if edit::declares(&text, class) {
        return Err(Failure::Error(format!(
            "`{file}` declares `{class}` already, so the new {what} would clash with it. \
             Nothing was changed. Choose another name"
        )));
    }
    if edit::imports_elsewhere(&text, class, import) {
        return Err(Failure::Error(format!(
            "`{file}` imports `{class}` from another path already, so the new {what} would not be the one registered. \
             Nothing was changed. Choose another name, or remove that `use`"
        )));
    }
    Ok(())
}

/// Generates `kind` in the package at `cwd` (`nest generate`). `feature` is the folder that a provider or a guard is
/// put into, and `None` for the other kinds. `with` has the fields of a resource that gets a table. Fails, without
/// changing anything, when a name is invalid, the feature is missing, a file or a class of the name exists, or the
/// project does not have what the fields need.
fn generate(
    kind: Kind,
    text: &str,
    feature: Option<&str>,
    with: Option<With>,
    cwd: &Path,
    out: &mut dyn Write,
) -> Result<(), Failure> {
    let name = Name::parse(text)?;
    // The other kinds live in the folder of their own name.
    let home = feature.map(Name::parse).transpose()?;
    if !cwd.join("Cargo.toml").is_file() {
        return Err(Failure::Error("no `Cargo.toml` here".to_owned()));
    }
    let home = home.as_ref().unwrap_or(&name);
    refuse_inception(kind, text, &name, home)?;
    let typed = feature.unwrap_or(text);
    let mut plan = Plan::default();
    let mut closing = None;
    match kind {
        Kind::Module | Kind::Resource => {
            closing = plan_feature(&mut plan, cwd, kind, &name, with)?;
        }
        Kind::Controller | Kind::Service | Kind::Provider => {
            plan_class(&mut plan, cwd, kind, &name, home, typed)?;
        }
        Kind::Guard => plan_guard(&mut plan, cwd, &name, home, typed)?,
    }
    plan.apply(cwd)?;
    for (path, _) in plan.creates() {
        writeln!(out, "created  {}", shown(path)).ok();
    }
    for (path, _) in plan.edits() {
        writeln!(out, "updated  {}", shown(path)).ok();
    }
    for note in plan.notes() {
        writeln!(out, "{note}").ok();
    }
    // The last line (rule CG11): nothing registers a guard, so the user has to name it.
    if kind == Kind::Guard {
        writeln!(
            out,
            "note: it does nothing until it is used: #[use_guards({}Guard)] on a controller or a route",
            name.pascal()
        )
        .ok();
    }
    if let Some(closing) = closing {
        writeln!(out, "{closing}").ok();
    }
    Ok(())
}

/// Refuses a file that would be a module inside a module of the same name, which clippy and so `pravel lint` refuse: a
/// provider named like its feature, and a guard of a feature named `guards` (rule CG18).
fn refuse_inception(kind: Kind, text: &str, name: &Name, home: &Name) -> Result<(), Failure> {
    if kind == Kind::Provider && name.snake() == home.snake() {
        return Err(Failure::Error(format!(
            "`{text}` is the name of the feature itself. Choose another name, such as `{}-repository`",
            home.kebab()
        )));
    }
    if kind == Kind::Guard && home.snake() == "guards" {
        return Err(Failure::Error(
            "`src/guards/guards` would be a module inside one of its own name, which clippy refuses. Nothing was changed. \
             Choose another feature, such as `common`"
                .to_owned(),
        ));
    }
    Ok(())
}

/// Plans the folder of a new module or resource and its registration in the crate root and the root module. Fails when
/// `src/<name>.rs` exists, for a resource also when the folder `src/<name>` exists, or when the root module has a class
/// of that name already. With fields it also fails as [`Ground::read`] and [`resource::plan`] do, and returns what is
/// printed last.
fn plan_feature(
    plan: &mut Plan,
    cwd: &Path,
    kind: Kind,
    name: &Name,
    with: Option<With>,
) -> Result<Option<String>, Failure> {
    let (snake, pascal, kebab) = (name.snake(), name.pascal(), name.kebab());
    let ground = match with {
        Some((fields, database)) => {
            if snake == "database" || snake == "migrations" {
                return Err(Failure::Error(format!(
                    "`src/{snake}` is where the {snake} of the application are. Nothing was changed. Choose another name"
                )));
            }
            let ground = Ground::read(&Cargo::from_env(), cwd, fields, database)?;
            Some((fields, ground))
        }
        None => None,
    };
    if cwd.join(format!("src/{snake}.rs")).exists() {
        return Err(Failure::Error(format!(
            "`src/{snake}.rs` already exists. Nothing was changed"
        )));
    }
    let folder = format!("src/{snake}");
    // A resource writes a whole folder, so it completes none that is there (rule CG12).
    if kind == Kind::Resource {
        refuse_existing(cwd, &folder)?;
    }
    let class = format!("{pascal}Module");
    let import = format!("crate::{snake}::{class}");
    refuse_clash(cwd, "src/app_module.rs", &class, &import, kind.word())?;
    let spellings = [
        class.clone(),
        format!("self::{class}"),
        format!("super::{class}"),
        import,
    ];
    let listed = ("src/app_module.rs", "imports");
    refuse_listed(cwd, listed, &class, &spellings, kind.word())?;
    let mod_file = format!("{folder}/mod.rs");
    let module_file = format!("{folder}/{snake}_module.rs");
    let mut root = vec![Step::Item(format!("pub mod {snake};"))];
    let mut closing = None;
    if let Some((fields, ground)) = ground {
        let now = SystemTime::now();
        let planned = resource::plan(plan, cwd, name, fields, &ground, now)?;
        root.extend(planned.root);
        closing = Some(planned.closing);
    } else if kind == Kind::Resource {
        plan.create(mod_file, templates::resource_mod_rs(&snake, &pascal));
        plan.create(module_file, templates::resource_module_rs(&snake, &pascal));
        plan.create(
            format!("{folder}/{snake}_controller.rs"),
            templates::resource_controller_rs(&snake, &pascal, &kebab),
        );
        plan.create(
            format!("{folder}/{snake}_service.rs"),
            templates::resource_service_rs(&snake, &pascal, &kebab),
        );
    } else {
        plan.create(mod_file, templates::feature_mod_rs(&snake, &pascal));
        plan.create(module_file, templates::feature_module_rs(&snake, &pascal));
    }
    let root_file = crate_root(cwd)?;
    plan_edit(plan, cwd, &root_file, &root);
    let import = format!("use crate::{snake}::{class};");
    let steps = registration(cwd, "src/app_module.rs", import, "imports", class);
    plan_edit(plan, cwd, "src/app_module.rs", &steps);
    Ok(closing)
}

/// Plans a controller, service or provider in the module `home`, which the user typed as `typed`, and its registration
/// there. A controller and a service are named after the module; a provider keeps its own name (rule CG8). Fails when
/// there is no such module or a class of the name exists.
fn plan_class(
    plan: &mut Plan,
    cwd: &Path,
    kind: Kind,
    name: &Name,
    home: &Name,
    typed: &str,
) -> Result<(), Failure> {
    let feature = home.snake();
    let folder = format!("src/{feature}");
    let module_file = format!("{folder}/{feature}_module.rs");
    let mod_file = format!("{folder}/mod.rs");
    if !cwd.join(&module_file).is_file() {
        return Err(Failure::Error(format!(
            "there is no module `{feature}`. Create it first: pravel generate module {typed}"
        )));
    }
    let pascal = home.pascal();
    let (stem, class, key, template) = match kind {
        Kind::Controller => (
            format!("{feature}_controller"),
            format!("{pascal}Controller"),
            "controllers",
            templates::feature_controller_rs(&feature, &pascal, &home.kebab()),
        ),
        Kind::Provider => (
            name.snake(),
            name.pascal(),
            "providers",
            templates::provider_rs(&feature, &name.pascal()),
        ),
        _ => (
            format!("{feature}_service"),
            format!("{pascal}Service"),
            "providers",
            templates::feature_service_rs(&feature, &pascal),
        ),
    };
    if kind == Kind::Provider {
        refuse_existing(cwd, &format!("{folder}/{stem}/mod.rs"))?;
        refuse_unusual_mod(cwd, &mod_file, &stem, "provider")?;
    }
    let exported = format!("self::{stem}::{class}");
    let what = kind.word();
    refuse_clash(cwd, &module_file, &class, &format!("super::{class}"), what)?;
    refuse_clash(cwd, &mod_file, &class, &exported, what)?;
    let spellings = [
        class.clone(),
        format!("self::{class}"),
        format!("super::{class}"),
        format!("crate::{feature}::{class}"),
    ];
    refuse_listed(cwd, (&module_file, key), &class, &spellings, what)?;
    plan.create(format!("{folder}/{stem}.rs"), template);
    let exports = [
        Step::Item(format!("pub mod {stem};")),
        Step::Item(format!("pub use self::{stem}::{class};")),
    ];
    let exported = plan_edit(plan, cwd, &mod_file, &exports);
    let import = format!("use super::{class};");
    let register = registration(cwd, &module_file, import, key, class);
    plan_dependent_edit(plan, cwd, &module_file, &register, (&mod_file, exported));
    Ok(())
}

/// The steps that register `class` in the list `key` of `file`: the `use` line `import` and the entry. The `use` is left
/// out when the list names the class by a path already, because nothing would use it.
fn registration(
    cwd: &Path,
    file: &str,
    import: String,
    key: &'static str,
    class: String,
) -> Vec<Step> {
    let by_path = fs::read_to_string(cwd.join(file))
        .is_ok_and(|text| edit::listed_by_path(&text, key, &class));
    let import = (!by_path).then_some(Step::Item(import));
    import
        .into_iter()
        .chain([Step::Entry { key, class }])
        .collect()
}

/// Plans a guard in `guards/` of the feature `home`, which the user typed as `typed` (rule CG10). No module changes.
/// Fails when the feature has no `mod.rs`, a file of one of the modules exists in another place, a `mod` or `use` line
/// would keep one of the new files from being compiled, or `guards/mod.rs` has a class of the name already.
fn plan_guard(
    plan: &mut Plan,
    cwd: &Path,
    name: &Name,
    home: &Name,
    typed: &str,
) -> Result<(), Failure> {
    let (feature, snake, pascal) = (home.snake(), name.snake(), name.pascal());
    let folder = format!("src/{feature}");
    let mod_file = format!("{folder}/mod.rs");
    if !cwd.join(&mod_file).is_file() {
        return Err(Failure::Error(format!(
            "there is no `{mod_file}`. Create the feature first: pravel generate module {typed}"
        )));
    }
    let guards_file = format!("{folder}/guards/mod.rs");
    let (stem, class) = (format!("{snake}_guard"), format!("{pascal}Guard"));
    refuse_existing(cwd, &format!("{folder}/guards.rs"))?;
    refuse_existing(cwd, &format!("{folder}/guards/{stem}/mod.rs"))?;
    refuse_unusual_mod(cwd, &mod_file, "guards", "guard")?;
    refuse_unusual_mod(cwd, &guards_file, &stem, "guard")?;
    let exported = format!("self::{stem}::{class}");
    refuse_clash(cwd, &guards_file, &class, &exported, "guard")?;
    plan.create(
        format!("{folder}/guards/{stem}.rs"),
        templates::guard_rs(&feature, &pascal),
    );
    // A `mod guards` of any visibility counts as there already.
    plan_edit(
        plan,
        cwd,
        &mod_file,
        &[Step::Item("pub mod guards;".to_owned())],
    );
    if cwd.join(&guards_file).symlink_metadata().is_ok() {
        let exports = [
            Step::Item(format!("pub mod {stem};")),
            Step::Item(format!("pub use self::{stem}::{class};")),
        ];
        plan_edit(plan, cwd, &guards_file, &exports);
    } else {
        plan.create(
            guards_file,
            templates::guards_mod_rs(&feature, &snake, &pascal),
        );
    }
    Ok(())
}

/// Refuses to generate `class` when the list `key` of the `#[module]` in `file` has another entry of that name, which
/// would be taken for the new class (rule CG19). `spellings` are the ways to write the new class itself. A file that is
/// missing or cannot be edited is left to [`plan_edit`].
fn refuse_listed(
    cwd: &Path,
    (file, key): (&str, &str),
    class: &str,
    spellings: &[String],
    what: &str,
) -> Result<(), Failure> {
    let Ok(text) = fs::read_to_string(cwd.join(file)) else {
        return Ok(());
    };
    let Some(entry) = edit::entry_in_the_way(&text, key, class, spellings) else {
        return Ok(());
    };
    Err(Failure::Error(format!(
        "`{file}` lists `{entry}` in `{key}` already, so the new {what} would not be the one registered. \
         Nothing was changed. Choose another name, or remove that entry"
    )))
}

/// Refuses to add `mod name` for a new `what` when `file` has a `mod` of that name that does not stand for the new file
/// or folder, or another item of that name (rule CG20). A file that is missing or unreadable is left to [`plan_edit`].
pub(crate) fn refuse_unusual_mod(
    cwd: &Path,
    file: &str,
    name: &str,
    what: &str,
) -> Result<(), Failure> {
    let Ok(text) = fs::read_to_string(cwd.join(file)) else {
        return Ok(());
    };
    if let Some(form) = edit::unusual_mod(&text, name) {
        return Err(Failure::Error(format!(
            "`{file}` declares `mod {name}` {form}, so the new {what} would not be the module that is compiled. \
             Nothing was changed. Write `mod {name};` there instead, or remove that declaration"
        )));
    }
    if edit::declares_type(&text, name)
        || edit::imports_elsewhere(&text, name, &format!("self::{name}"))
    {
        return Err(Failure::Error(format!(
            "`{file}` has another item named `{name}`, so `mod {name}` would clash with it. Nothing was changed. \
             Rename or remove that item"
        )));
    }
    Ok(())
}

/// Refuses to go on when `file`, a file or a folder, is there already: a command never adds to it or makes a second
/// file for one module (rules CG12 and CG13).
fn refuse_existing(cwd: &Path, file: &str) -> Result<(), Failure> {
    if cwd.join(file).symlink_metadata().is_err() {
        return Ok(());
    }
    Err(Failure::Error(format!(
        "`{file}` already exists. Nothing was changed"
    )))
}

/// The crate root of the package at `cwd`: `src/lib.rs`, or `src/main.rs` without one.
fn crate_root(cwd: &Path) -> Result<String, Failure> {
    ["src/lib.rs", "src/main.rs"]
        .into_iter()
        .find(|file| cwd.join(file).is_file())
        .map(str::to_owned)
        .ok_or_else(|| {
            Failure::Error("there is neither `src/lib.rs` nor `src/main.rs` here".to_owned())
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// CP1: a checkout of `cargo install --git` stands for GitHub, a copy of the repository for itself, and anything
    /// else for the version.
    #[test]
    fn cp1_b_the_source_follows_the_build() {
        let checkout = Path::new("/home/ann/.cargo/git/checkouts/pravel-1f/22/crates/cli/../..");
        assert!(matches!(source_of(checkout), PravelSource::Git));
        let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        assert!(matches!(source_of(&here), PravelSource::Repository(_)));
        let registry = Path::new("/home/ann/.cargo/registry/src/pravel-cli-0.1.0/../..");
        assert!(matches!(source_of(registry), PravelSource::Version));
    }
}
