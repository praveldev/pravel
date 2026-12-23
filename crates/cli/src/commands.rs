//! The commands: they parse arguments, build a [`Plan`], apply it and report.

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

use crate::{
    edit,
    names::Name,
    plan::{Plan, shown},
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
  pravel start [app]                    build and run (cargo run); --watch restarts on changes
  pravel build [app]                    build (cargo build)
  pravel build desktop [app]            installers of an application with a window (cargo tauri build)
  pravel test [app]                     run the tests (cargo test)
  pravel lint                           clippy on the workspace, warnings are errors
  pravel format [--check]               rustfmt on the workspace
  pravel add <package>...               add dependencies (cargo add)
  pravel add app                        put the application into a desktop window (pravel-app)
  pravel remove <package>...            remove dependencies (cargo remove)
  pravel <command> --help               options of a command
  pravel --help | --version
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
        [word, rest @ ..] if Verb::parse(word).is_some() => {
            let verb = Verb::parse(word)
                .ok_or_else(|| Failure::Usage(format!("unknown command `{word}`")))?;
            tool::command(verb, rest, cwd, out, err)
        }
        [other, ..] => Err(Failure::Usage(format!("unknown command `{other}`"))),
    }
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

/// Reads the arguments of `generate`: a kind and a name.
fn generate_command(args: &[&str], cwd: &Path, out: &mut dyn Write) -> Result<(), Failure> {
    let (kind, name) = match args {
        [] => {
            return Err(Failure::Usage(
                "`generate` needs module, controller or service".to_owned(),
            ));
        }
        [kind, rest @ ..] => {
            let kind = match *kind {
                "module" | "mo" => Kind::Module,
                "controller" | "co" => Kind::Controller,
                "service" | "s" => Kind::Service,
                other => return Err(Failure::Usage(format!("unknown generator `{other}`"))),
            };
            match rest {
                [] => return Err(Failure::Usage("`generate` needs a name".to_owned())),
                [name] => (kind, *name),
                [_, extra, ..] => {
                    return Err(Failure::Usage(format!("unexpected argument `{extra}`")));
                }
            }
        }
    };
    generate(kind, name, cwd, out)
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
    fs::canonicalize(dir).ok()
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
pub(crate) enum Step {
    /// A `use` or `mod` line.
    Item(String),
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
            Self::Entry { key, class } => format!("{key} = [{class}]"),
        }
    }

    /// Applies the step to `source` (rule CG3).
    fn apply(&self, source: &str) -> Result<String, String> {
        match self {
            Self::Item(line) => edit::add_item(source, line),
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

/// Generates a module, controller or service in the package at `cwd` (`nest generate`).
fn generate(kind: Kind, text: &str, cwd: &Path, out: &mut dyn Write) -> Result<(), Failure> {
    let name = Name::parse(text)?;
    if !cwd.join("Cargo.toml").is_file() {
        return Err(Failure::Error("no `Cargo.toml` here".to_owned()));
    }
    let (snake, pascal, kebab) = (name.snake(), name.pascal(), name.kebab());
    let folder = format!("src/{snake}");
    let module_file = format!("{folder}/{snake}_module.rs");
    let mod_file = format!("{folder}/mod.rs");
    let mut plan = Plan::default();
    match kind {
        Kind::Module => {
            if cwd.join(format!("src/{snake}.rs")).exists() {
                return Err(Failure::Error(format!(
                    "`src/{snake}.rs` already exists. Nothing was changed"
                )));
            }
            let class = format!("{pascal}Module");
            let import = format!("crate::{snake}::{class}");
            refuse_clash(cwd, "src/app_module.rs", &class, &import, "module")?;
            plan.create(&mod_file, templates::feature_mod_rs(&snake, &pascal));
            plan.create(&module_file, templates::feature_module_rs(&snake, &pascal));
            let root_file = crate_root(cwd)?;
            plan_edit(
                &mut plan,
                cwd,
                &root_file,
                &[Step::Item(format!("pub mod {snake};"))],
            );
            let steps = [
                Step::Item(format!("use crate::{snake}::{pascal}Module;")),
                Step::Entry {
                    key: "imports",
                    class: format!("{pascal}Module"),
                },
            ];
            plan_edit(&mut plan, cwd, "src/app_module.rs", &steps);
        }
        Kind::Controller | Kind::Service => {
            if !cwd.join(&module_file).is_file() {
                return Err(Failure::Error(format!(
                    "there is no module `{snake}`. Create it first: pravel generate module {text}"
                )));
            }
            let (what, class, key, file, template) = match kind {
                Kind::Controller => (
                    "controller",
                    format!("{pascal}Controller"),
                    "controllers",
                    format!("{folder}/{snake}_controller.rs"),
                    templates::feature_controller_rs(&snake, &pascal, &kebab),
                ),
                _ => (
                    "service",
                    format!("{pascal}Service"),
                    "providers",
                    format!("{folder}/{snake}_service.rs"),
                    templates::feature_service_rs(&snake, &pascal),
                ),
            };
            let exported = format!("self::{snake}_{what}::{class}");
            refuse_clash(cwd, &module_file, &class, &format!("super::{class}"), what)?;
            refuse_clash(cwd, &mod_file, &class, &exported, what)?;
            plan.create(&file, template);
            let exports = [
                Step::Item(format!("pub mod {snake}_{what};")),
                Step::Item(format!("pub use self::{snake}_{what}::{class};")),
            ];
            let exported = plan_edit(&mut plan, cwd, &mod_file, &exports);
            let register = [
                Step::Item(format!("use super::{class};")),
                Step::Entry { key, class },
            ];
            plan_dependent_edit(
                &mut plan,
                cwd,
                &module_file,
                &register,
                (&mod_file, exported),
            );
        }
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
    Ok(())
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
