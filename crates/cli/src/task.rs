//! The commands that run Cargo: their arguments, their help and the arguments they give to Cargo (rule CR4).

/// What a command does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verb {
    /// Builds and runs an application (`nest start`).
    Start,
    /// Builds a package (`nest build`).
    Build,
    /// Runs the tests of a package.
    Test,
    /// Runs clippy on the workspace.
    Lint,
    /// Runs rustfmt on the workspace.
    Format,
    /// Checks format, lints and tests, and changes nothing.
    Check,
    /// Tells what an application is made of.
    Info,
    /// Adds dependencies (`npm install <package>`).
    Add,
    /// Removes dependencies (`npm uninstall <package>`).
    Remove,
    /// Replaces the skills for AI assistants, which NestJS has no counterpart of.
    Update,
}

impl Verb {
    /// Finds the verb a command line starts with.
    pub fn parse(word: &str) -> Option<Self> {
        Some(match word {
            "start" => Self::Start,
            "build" => Self::Build,
            "test" => Self::Test,
            "lint" => Self::Lint,
            "format" => Self::Format,
            "check" => Self::Check,
            "info" => Self::Info,
            "add" => Self::Add,
            "remove" => Self::Remove,
            "update" => Self::Update,
            _ => return None,
        })
    }

    /// Returns the name of the command.
    pub fn name(self) -> &'static str {
        match self {
            Self::Start => "start",
            Self::Build => "build",
            Self::Test => "test",
            Self::Lint => "lint",
            Self::Format => "format",
            Self::Check => "check",
            Self::Info => "info",
            Self::Add => "add",
            Self::Remove => "remove",
            Self::Update => "update",
        }
    }

    /// Tells whether the command can repeat its work when a file changes.
    fn can_watch(self) -> bool {
        matches!(self, Self::Start | Self::Build | Self::Test)
    }

    /// Tells whether the command names a package to act on as its first argument (`[app]`).
    fn takes_app(self) -> bool {
        self.can_watch() || self == Self::Info
    }

    /// Tells whether the command takes dependency names.
    fn takes_dependencies(self) -> bool {
        matches!(self, Self::Add | Self::Remove)
    }

    /// Returns the help of the command, printed by `--help` and after a mistake.
    pub fn help(self) -> &'static str {
        match self {
            Self::Start => START_HELP,
            Self::Build => BUILD_HELP,
            Self::Test => TEST_HELP,
            Self::Lint => LINT_HELP,
            Self::Format => FORMAT_HELP,
            Self::Check => CHECK_HELP,
            Self::Info => INFO_HELP,
            Self::Add => ADD_HELP,
            Self::Remove => REMOVE_HELP,
            Self::Update => UPDATE_HELP,
        }
    }
}

/// The help of `start`.
const START_HELP: &str = "\
Usage: pravel start [app] [options] [-- <arguments of the application>]

Builds the application and runs it (cargo run; cargo tauri dev for an application whose tauri.conf.json sets
build.devUrl). [app] is a package of the workspace; without it, the package of the current folder. It warns about a block that declares an empty class which nothing names (see `pravel lint`).

Options:
  -w, --watch            build again and restart the application when a source file changes
      --release, --prod  build with optimizations
      --bin <name>       the binary to run, when the package has several
  -F, --features <list>  features to enable, separated by commas
  -h, --help             print this help
";

/// The help of `build`.
const BUILD_HELP: &str = "\
Usage: pravel build [app] [options]

Builds a package (cargo build). [app] is a package of the workspace; without it, the package of the current folder.
It warns about a block that declares an empty class which nothing names (see `pravel lint`).

`pravel build desktop [app]` makes a release build with installers of an application with a window
(cargo tauri build, which needs `cargo install tauri-cli`). What follows `--` goes to that tool. A package named
`desktop` wins over the target.

Options:
  -w, --watch            build again when a source file changes
      --release, --prod  build with optimizations
  -F, --features <list>  features to enable, separated by commas
  -h, --help             print this help
";

/// The help of `test`.
const TEST_HELP: &str = "\
Usage: pravel test [app] [options] [-- <arguments of the test program>]

Runs the tests of a package (cargo test). [app] is a package of the workspace; without it, the package of the current
folder.

Options:
  -w, --watch            run the tests again when a source file changes
      --release, --prod  build with optimizations
  -F, --features <list>  features to enable, separated by commas
  -h, --help             print this help
";

/// The help of `lint`.
const LINT_HELP: &str = "\
Usage: pravel lint

Runs clippy on every package and target of the workspace, with warnings as errors
(cargo clippy --workspace --all-targets -- -D warnings). It also fails for an `#[injectable]`, `#[controller]`,
`#[gateway]` or `#[commands]` block that declares an empty class which nothing in the workspace names: a mistyped class name or a missing
`use`. Write `fn constructor();` in the block when an empty class is meant.

It warns about feature folders whose sources use each other in a loop. A warning does not change the exit code. List a loop
that is meant in Cargo.toml: `allowed-loops = [[\"jobs\", \"profiles\"]]` in `[package.metadata.pravel]`.

It also warns about a method named like a lifecycle hook in a block that no macro of pravel reads, which never
runs, and about a `#[global]` module that no `imports` lists.

Options:
  -h, --help             print this help
";

/// The help of `format`.
const FORMAT_HELP: &str = "\
Usage: pravel format [--check]

Formats every package of the workspace (cargo fmt --all).

Options:
      --check            change nothing; fail when a file is not formatted
  -h, --help             print this help
";

/// The help of `check`.
const CHECK_HELP: &str = "\
Usage: pravel check [--json]

Checks the whole workspace in one run and changes nothing: the format (cargo fmt --check), what `pravel lint` checks, and
the tests (cargo test --workspace). The tests are skipped when the code does not compile. The exit code is 0 when all of
it passed. The problems are printed at the end; until then the command tells which step runs.

Options:
      --json             print the result as JSON on one line, for a program such as an AI assistant
  -h, --help             print this help
";

/// The help of `info`.
const INFO_HELP: &str = "\
Usage: pravel info [app] [--json]

Tells what an application is made of: its modules with their lists, its controllers, gateways and injectables with what
they need, and its routes. [app] is a package of the workspace; without it, the package of the current folder.

It reads the sources and builds nothing, so it also works while the code does not compile. What a macro or code by hand
creates, such as an `impl Module for` or a `RouteBuilder`, is not seen.

Options:
      --json             print the result as JSON on one line, for a program such as an AI assistant
  -h, --help             print this help
";

/// The help of `add`.
const ADD_HELP: &str = "\
Usage: pravel add <package>... [options]

Adds dependencies to the package of the current folder (cargo add). `pravel add app` puts the application into a
desktop window: it adds pravel-app and writes the files of the window, and overwrites none. A package can have a version (serde@1). The
packages of pravel (pravel-websockets, ...) come from where the `pravel` dependency of the project comes from: their
repositories on GitHub, a folder next to it, or the same version. In an application of `pravel new`, the skill of an
extension for AI assistants is copied to .claude/skills.

Options:
  -F, --features <list>  features to enable, separated by commas
  -D, --dev              add to the dev-dependencies
  -p, --package <name>   the package to change, when the folder is in none
      --no-default-features, --optional
      --path <dir>, --git <url>, --branch <name>, --tag <name>, --rev <id>, --rename <name>
                         passed on to cargo add
  -h, --help             print this help
";

/// The help of `remove`.
const REMOVE_HELP: &str = "\
Usage: pravel remove <package>... [options]

Removes dependencies from the package of the current folder (cargo remove).

Options:
  -D, --dev              remove from the dev-dependencies
  -p, --package <name>   the package to change, when the folder is in none
  -h, --help             print this help
";

/// The help of `update`.
const UPDATE_HELP: &str = "\
Usage: pravel update --skills [name]... [options]

Replaces the skills for AI assistants in .claude/skills by those of the versions that the application uses. A skill that
you changed is kept. Versions in Cargo.toml do not change. It uses no network.

Options:
      --force            with names: replace a changed skill too, and keep yours as SKILL.md.old
  -p, --package <name>   the package, when the folder is in none
      --json             print the result as JSON on one line, for a program such as an AI assistant
  -h, --help             print this help
";

/// What `update` without `--skills` says (rule SK9).
const ONLY_SKILLS: &str = "only the skills for AI assistants can be updated: `pravel update --skills`. For a new version of pravel, change it in Cargo.toml for every crate of pravel, and read the changelog";

/// The options of `add` that go to Cargo as they are, with whether they take a value.
const ADD_PASSED_ON: [(&str, bool); 8] = [
    ("--no-default-features", false),
    ("--optional", false),
    ("--path", true),
    ("--git", true),
    ("--branch", true),
    ("--tag", true),
    ("--rev", true),
    ("--rename", true),
];

/// The options that take no value, which `--option=value` would give one.
const TAKES_NO_VALUE: [&str; 14] = [
    "--skills",
    "--force",
    "--json",
    "--help",
    "--watch",
    "--release",
    "--prod",
    "--check",
    "--dev",
    "--no-default-features",
    "--optional",
    "-h",
    "-w",
    "-D",
];

/// Returns the value of `option`: the text after `=`, else the next argument. Fails when there is none.
fn value<'a>(
    inline: Option<&str>,
    args: &mut impl Iterator<Item = &'a str>,
    option: &str,
) -> Result<String, String> {
    let given = match inline {
        Some(text) => Some(text),
        // A value that looks like an option is a forgotten value; `--bin=-x` writes one on purpose.
        None => args.next().filter(|next| !next.starts_with('-')),
    };
    given
        .map(str::to_owned)
        .ok_or_else(|| format!("`{option}` needs a value"))
}

/// Tells whether a dependency named `name` is a package of pravel, which must match the version of the project.
pub fn is_pravel(name: &str) -> bool {
    name == "pravel" || name.starts_with("pravel-")
}

/// A command with its arguments, checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Task {
    /// What it does.
    pub verb: Verb,
    /// The package to act on, from `[app]` or `--package`.
    pub app: Option<String>,
    /// The package of `build desktop` or `build mobile`, when `app` holds the target.
    pub second: Option<String>,
    /// Whether to repeat the work when a file changes.
    pub watch: bool,
    /// Whether to build with optimizations.
    pub release: bool,
    /// The binary `start` runs.
    pub bin: Option<String>,
    /// The features to enable.
    pub features: Vec<String>,
    /// Whether `format` only checks, or `add` and `remove` act on the dev-dependencies.
    pub flag: bool,
    /// Whether `check`, `info` and `update` print JSON.
    pub json: bool,
    /// Whether `update` was asked for the skills, the only thing it updates.
    pub skills: bool,
    /// Whether `update` replaces a changed skill too.
    pub force: bool,
    /// What follows `--`.
    pub rest: Vec<String>,
    /// The dependencies `add` and `remove` act on, or the skills `update` is limited to.
    pub dependencies: Vec<String>,
    /// The options of `add` that go to Cargo as they are.
    pub passed_on: Vec<String>,
}

/// What a command line asks for.
#[derive(Debug, PartialEq, Eq)]
pub enum Parsed {
    /// Print the help of the command.
    Help,
    /// Run the command.
    Task(Box<Task>),
}

impl Task {
    /// Creates a command without arguments.
    fn new(verb: Verb) -> Self {
        Self {
            verb,
            app: None,
            second: None,
            watch: false,
            release: false,
            bin: None,
            features: Vec::new(),
            flag: false,
            json: false,
            skills: false,
            force: false,
            rest: Vec::new(),
            dependencies: Vec::new(),
            passed_on: Vec::new(),
        }
    }

    /// Reads the arguments that follow the command. Fails with a message for the user when they are wrong.
    pub fn parse(verb: Verb, args: &[&str]) -> Result<Parsed, String> {
        let mut task = Self::new(verb);
        let mut args = args.iter().copied();
        while let Some(argument) = args.next() {
            let (name, inline) = match argument.split_once('=') {
                Some((name, value)) if name.starts_with("--") => (name, Some(value)),
                _ => (argument, None),
            };
            if inline.is_some() && TAKES_NO_VALUE.contains(&name) {
                return Err(format!("`{name}` takes no value"));
            }
            match name {
                "--help" | "-h" => return Ok(Parsed::Help),
                "--" if verb.can_watch() => {
                    task.rest = args.by_ref().map(str::to_owned).collect();
                }
                "--watch" | "-w" if verb.can_watch() => task.watch = true,
                "--release" | "--prod" if verb.can_watch() => task.release = true,
                "--bin" if verb == Verb::Start => task.bin = Some(value(inline, &mut args, name)?),
                "--features" | "-F" if verb.can_watch() || verb == Verb::Add => {
                    let list = value(inline, &mut args, name)?;
                    task.features
                        .extend(list.split(',').filter(|f| !f.is_empty()).map(str::to_owned));
                }
                "--check" if verb == Verb::Format => task.flag = true,
                "--json" if matches!(verb, Verb::Check | Verb::Info | Verb::Update) => {
                    task.json = true
                }
                "--skills" if verb == Verb::Update => task.skills = true,
                "--force" if verb == Verb::Update => task.force = true,
                "--dev" | "-D" if verb.takes_dependencies() => task.flag = true,
                "--package" | "-p" if verb.takes_dependencies() || verb == Verb::Update => {
                    task.app = Some(value(inline, &mut args, name)?)
                }
                _ if verb == Verb::Add
                    && ADD_PASSED_ON.iter().any(|(option, _)| *option == name) =>
                {
                    task.passed_on.push(name.to_owned());
                    if ADD_PASSED_ON
                        .iter()
                        .any(|(option, takes)| *option == name && *takes)
                    {
                        task.passed_on.push(value(inline, &mut args, name)?);
                    }
                }
                _ if name.starts_with('-') && name.len() > 1 => {
                    return Err(format!(
                        "unknown option `{name}` for `pravel {}`",
                        verb.name()
                    ));
                }
                _ if verb.takes_app() && task.app.is_none() => task.app = Some(argument.to_owned()),
                _ if task.second.is_none() && task.target().is_some() => {
                    task.second = Some(argument.to_owned())
                }
                _ if verb.takes_dependencies() || verb == Verb::Update => {
                    task.dependencies.push(argument.to_owned())
                }
                _ => return Err(format!("unexpected argument `{argument}`")),
            }
        }
        if verb.takes_dependencies() && task.dependencies.is_empty() {
            return Err(format!("`{}` needs the name of a package", verb.name()));
        }
        if verb == Verb::Update && !task.skills {
            return Err(ONLY_SKILLS.to_owned());
        }
        if task.force && task.dependencies.is_empty() {
            return Err(
                "`--force` needs the names of the skills: pravel update --skills <name> --force"
                    .to_owned(),
            );
        }
        Ok(Parsed::Task(Box::new(task)))
    }

    /// Returns `desktop` or `mobile` when the command is `build` and its first name is one of these targets.
    pub fn target(&self) -> Option<&str> {
        self.app
            .as_deref()
            .filter(|word| self.verb == Verb::Build && matches!(*word, "desktop" | "mobile"))
    }

    /// Tells whether `add` has to know where `pravel` comes from: a package of pravel is named without a version or a
    /// source (rule CA2).
    pub fn needs_origin(&self) -> bool {
        let sourced = self.passed_on.iter().any(|a| a == "--path" || a == "--git");
        let plain = |name: &String| !name.contains('@') && is_pravel(name);
        self.verb == Verb::Add && !sourced && self.dependencies.iter().any(plain)
    }

    /// Returns `--release` and `--features`, as they go to Cargo.
    fn build_options(&self) -> Vec<String> {
        let mut options = Vec::new();
        if self.release {
            options.push("--release".to_owned());
        }
        if !self.features.is_empty() {
            options.extend(["--features".to_owned(), self.features.join(",")]);
        }
        options
    }

    /// Returns the arguments `cargo` gets for this command (rule CR4). `package` is the package it acts on; `bin` is
    /// the binary `start` runs. Both are `None` for `lint` and `format`.
    pub fn cargo_args(&self, package: Option<&str>, bin: Option<&str>) -> Vec<String> {
        let words = |list: &'static [&'static str]| list.iter().map(|word| (*word).to_owned());
        let named = package
            .into_iter()
            .flat_map(|name| ["-p".to_owned(), name.to_owned()]);
        let mut args: Vec<String> = match self.verb {
            Verb::Start => words(&["run"]).chain(named).collect(),
            Verb::Build => words(&["build"]).chain(named).collect(),
            Verb::Test => words(&["test"]).chain(named).collect(),
            Verb::Lint => words(&[
                "clippy",
                "--workspace",
                "--all-targets",
                "--",
                "-D",
                "warnings",
            ])
            .collect(),
            Verb::Format => words(&["fmt", "--all"])
                .chain(self.flag.then(|| "--check".to_owned()))
                .collect(),
            // `check` writes its calls itself, and `info` and `update` make none.
            Verb::Check | Verb::Info | Verb::Update => Vec::new(),
            Verb::Add => words(&["add"]).chain(named).collect(),
            Verb::Remove => words(&["remove"]).chain(named).collect(),
        };
        if let (Verb::Start, Some(bin)) = (self.verb, bin) {
            args.extend(["--bin".to_owned(), bin.to_owned()]);
        }
        match self.verb {
            Verb::Start | Verb::Build | Verb::Test => args.extend(self.build_options()),
            Verb::Add | Verb::Remove => {
                args.extend(self.dependencies.iter().cloned());
                if self.flag {
                    args.push("--dev".to_owned());
                }
                if self.verb == Verb::Add && !self.features.is_empty() {
                    args.extend(["--features".to_owned(), self.features.join(",")]);
                }
                args.extend(self.passed_on.iter().cloned());
            }
            Verb::Lint | Verb::Format | Verb::Check | Verb::Info | Verb::Update => {}
        }
        if matches!(self.verb, Verb::Start | Verb::Test) && !self.rest.is_empty() {
            args.push("--".to_owned());
            args.extend(self.rest.iter().cloned());
        }
        args
    }

    /// Returns the arguments of the build that comes before a restart of `start --watch`.
    pub fn build_args(&self, package: &str, bin: &str) -> Vec<String> {
        let mut args = vec!["build".to_owned(), "-p".to_owned(), package.to_owned()];
        args.extend(["--bin".to_owned(), bin.to_owned()]);
        args.extend(self.build_options());
        args
    }

    /// Returns the arguments of the check that comes before that build where a running program cannot be replaced.
    pub fn check_args(&self, package: &str, bin: &str) -> Vec<String> {
        let mut args = self.build_args(package, bin);
        args.splice(..1, ["check".to_owned()]);
        args
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Reads the arguments of a command and returns the task, which must be valid.
    fn task(verb: Verb, args: &[&str]) -> Task {
        match Task::parse(verb, args) {
            Ok(Parsed::Task(task)) => *task,
            other => panic!("not a task: {other:?}"),
        }
    }

    /// Returns the arguments of `cargo` as words.
    fn words(args: Vec<String>) -> String {
        args.join(" ")
    }

    /// CR4: the arguments each command gives to Cargo.
    #[test]
    fn cr4_a_arguments_for_cargo() {
        let start = task(
            Verb::Start,
            &[
                "cats",
                "--release",
                "-F",
                "a,b",
                "--features=c",
                "--",
                "--port",
                "1",
            ],
        );
        assert_eq!(
            words(start.cargo_args(Some("cats"), Some("cats"))),
            "run -p cats --bin cats --release --features a,b,c -- --port 1"
        );
        assert_eq!(
            words(task(Verb::Start, &["--prod"]).cargo_args(Some("x"), Some("y"))),
            "run -p x --bin y --release"
        );
        assert_eq!(
            words(task(Verb::Build, &["x", "-w"]).cargo_args(Some("x"), None)),
            "build -p x"
        );
        let test = task(Verb::Test, &["--", "--nocapture", "name"]);
        assert_eq!(
            words(test.cargo_args(Some("x"), None)),
            "test -p x -- --nocapture name"
        );
        assert_eq!(
            words(task(Verb::Lint, &[]).cargo_args(None, None)),
            "clippy --workspace --all-targets -- -D warnings"
        );
        assert_eq!(
            words(task(Verb::Format, &[]).cargo_args(None, None)),
            "fmt --all"
        );
        assert_eq!(
            words(task(Verb::Format, &["--check"]).cargo_args(None, None)),
            "fmt --all --check"
        );
    }

    /// CR4: the build that comes before a restart has the options of the build and not those of the application.
    #[test]
    fn cr4_b_the_build_before_a_restart() {
        let start = task(Verb::Start, &["--release", "--features", "a", "--", "--x"]);
        assert_eq!(
            words(start.build_args("p", "b")),
            "build -p p --bin b --release --features a"
        );
        assert_eq!(
            words(start.check_args("p", "b")),
            "check -p p --bin b --release --features a"
        );
    }

    /// CR4: an argument that is not in the table is a usage error, for the command and not for another one.
    #[test]
    fn cr4_c_usage_errors() {
        let error = |verb, args: &[&str]| Task::parse(verb, args).unwrap_err();
        assert_eq!(
            error(Verb::Lint, &["--watch"]),
            "unknown option `--watch` for `pravel lint`"
        );
        assert_eq!(
            error(Verb::Build, &["--bin", "x"]),
            "unknown option `--bin` for `pravel build`"
        );
        assert_eq!(error(Verb::Start, &["a", "b"]), "unexpected argument `b`");
        assert_eq!(error(Verb::Start, &["--bin"]), "`--bin` needs a value");
        assert_eq!(error(Verb::Lint, &["x"]), "unexpected argument `x`");
        assert_eq!(error(Verb::Add, &[]), "`add` needs the name of a package");
        assert_eq!(Task::parse(Verb::Test, &["-h"]), Ok(Parsed::Help));
    }

    /// CR4: an option without a value takes none, and a value that looks like an option is a forgotten one, unless it
    /// is written with `=`.
    #[test]
    fn cr4_d_values_are_checked() {
        let error = |verb, args: &[&str]| Task::parse(verb, args).unwrap_err();
        assert_eq!(
            error(Verb::Start, &["--release=false"]),
            "`--release` takes no value"
        );
        assert_eq!(
            error(Verb::Test, &["--watch=no"]),
            "`--watch` takes no value"
        );
        assert_eq!(
            error(Verb::Format, &["--check=1"]),
            "`--check` takes no value"
        );
        assert_eq!(
            error(Verb::Build, &["--features", "--release"]),
            "`--features` needs a value"
        );
        assert_eq!(
            error(Verb::Start, &["--bin", "--watch"]),
            "`--bin` needs a value"
        );
        assert_eq!(
            error(Verb::Add, &["x", "--rename", "-D"]),
            "`--rename` needs a value"
        );
        assert_eq!(task(Verb::Start, &["--bin=-x"]).bin.as_deref(), Some("-x"));
        assert_eq!(
            task(Verb::Start, &["--", "--release=false", "-x"]).rest,
            ["--release=false", "-x"]
        );
    }

    /// CA1: the arguments `add` and `remove` give to Cargo, with what is passed on.
    #[test]
    fn ca1_a_add_and_remove() {
        let add = task(
            Verb::Add,
            &[
                "serde@1",
                "tokio",
                "-D",
                "-F",
                "a,b",
                "--no-default-features",
                "--git",
                "u",
            ],
        );
        assert_eq!(
            words(add.cargo_args(Some("p"), None)),
            "add -p p serde@1 tokio --dev --features a,b --no-default-features --git u"
        );
        let remove = task(Verb::Remove, &["serde", "-p", "q"]);
        assert_eq!(
            words(remove.cargo_args(remove.app.as_deref(), None)),
            "remove -p q serde"
        );
        assert_eq!(
            Task::parse(Verb::Remove, &["x", "--features", "a"]).unwrap_err(),
            "unknown option `--features` for `pravel remove`"
        );
    }
}
