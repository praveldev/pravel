//! The commands that run Cargo: `start`, `build`, `test`, `lint`, `format`, `add` and `remove` (section 5.6 of the design notes).

use std::{
    collections::{BTreeMap, HashSet},
    fs,
    io::Write,
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant},
};

use crate::{
    app,
    cargo::{Cargo, exit_code},
    check,
    commands::Failure,
    empty_class::{self, Finding},
    folder_loops, info,
    process::{GRACE, Running, describe},
    project::{Origin, Package, Project, TAURI_CONFIG},
    signals, silent, skills,
    task::{Parsed, Task, Verb, is_pravel},
    watch::{Looker, POLL, Watcher},
};

/// How often a wait looks for a signal.
const SLICE: Duration = Duration::from_millis(25);

/// Runs the command `verb` with the arguments that follow it. Results go to `out`, notices to `err`. Returns the exit
/// code, which is Cargo's own. Without `--watch` on Unix this process is replaced by Cargo and does not return.
pub fn command(
    verb: Verb,
    args: &[&str],
    cwd: &Path,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<u8, Failure> {
    let task = match Task::parse(verb, args) {
        Ok(Parsed::Help) => {
            write!(out, "{}", verb.help()).ok();
            return Ok(0);
        }
        Ok(Parsed::Task(task)) => task,
        Err(message) => return Err(Failure::Help(message, verb.help())),
    };
    let cargo = Cargo::from_env();
    let result = match verb {
        Verb::Lint => lint(&task, &cargo, cwd, err),
        Verb::Check => check::run(&task, &cargo, cwd, out, err),
        Verb::Info => info::run(&task, &cargo, cwd, out),
        Verb::Update => skills::update(&task, &cargo, cwd, out),
        Verb::Format => cargo.replace_by(&task.cargo_args(None, None), cwd),
        Verb::Add => match app::requested(&task) {
            Ok(true) => app::add(&task, &cargo, cwd, out),
            Ok(false) => add(&task, &cargo, cwd, out, err),
            Err(message) => Err(message),
        },
        _ => with_project(&task, &cargo, cwd, out, err),
    };
    out.flush().ok();
    err.flush().ok();
    result.map_err(Failure::Error)
}

/// Reads the project, chooses the package and runs the command on it.
fn with_project(
    task: &Task,
    cargo: &Cargo,
    cwd: &Path,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<u8, String> {
    // `remove` needs no dependency graph, which may be broken: the packages of the workspace are enough.
    let graph = task.verb != Verb::Remove;
    let project = Project::parse(&cargo.metadata(cwd, graph)?)?;
    if let Some(target) = task.target()
        && project.find(target).is_none()
    {
        return app::build_target(target, task, cargo, &project, cwd, out, err);
    }
    if let Some(extra) = &task.second {
        return Err(format!("unexpected argument `{extra}`"));
    }
    let package = project.select(task.app.as_deref(), cwd, task.verb == Verb::Start)?;
    if task.verb == Verb::Start && package.is_app() && package.window_config().dev_url {
        // The tool of Tauri starts the server of the page and watches the files itself.
        app::check_tool(cargo, &package.dir)?;
        warn_about_empty_classes(&project, package, err);
        return cargo.replace_by(&app::dev_args(task), &package.dir);
    }
    if task.verb == Verb::Build
        && task.release
        && package.is_app()
        && package.window_config().dev_url
    {
        writeln!(
            err,
            "warning: `build.devUrl` is set, so this program would load its page from that address. For a program to hand out, run `pravel build desktop`"
        )
        .ok();
    }
    let bin = match task.verb {
        Verb::Start => Some(Project::binary(package, task.bin.as_deref())?),
        _ => None,
    };
    if !task.watch {
        warn_about_empty_classes(&project, package, err);
        return cargo.replace_by(&task.cargo_args(Some(&package.name), bin.as_deref()), cwd);
    }
    let name = package.name.clone();
    let watching = Watching {
        task,
        cargo,
        project,
        name,
        bin,
        cwd,
    };
    watching.run(out, err)
}

/// Finds the blocks of `package` that declare an empty class which nothing names (rule CR10). The other packages of the
/// workspace are read only for a name that `package` does not use.
fn empty_classes(project: &Project, package: &Package) -> Vec<Finding> {
    empty_class::find(&[package], &project.members())
}

/// Prints a warning for each block that declares an empty class which nothing names (rule CR10). The command goes on.
pub(crate) fn warn_about_empty_classes(project: &Project, package: &Package, err: &mut dyn Write) {
    for finding in empty_classes(project, package) {
        write!(err, "{}", finding.report(&project.root, "warning")).ok();
    }
}

/// Runs clippy on the workspace (rule CR4), and looks for blocks that declare an empty class which nothing names (rule
/// CR10), for feature folders that use each other (rules FL-1 to FL-11), and for what compiles and silently does not
/// run (see [`silent`]). Without any finding, this process is replaced by Cargo. With some, Cargo runs first and its
/// output comes before them. Folders that use each other and what is silent are warnings, which do not change the exit
/// code; an empty class is an error, and the exit code is then 1 when Cargo
/// succeeded.
fn lint(task: &Task, cargo: &Cargo, cwd: &Path, err: &mut dyn Write) -> Result<u8, String> {
    let args = task.cargo_args(None, None);
    // A folder in no project, or metadata that does not read, is for Cargo to report.
    let project = cargo
        .metadata(cwd, false)
        .ok()
        .and_then(|json| Project::parse(&json).ok());
    let Some(project) = project else {
        return cargo.replace_by(&args, cwd);
    };
    let members = project.members();
    let unusable: Vec<String> = members
        .iter()
        .filter_map(|member| folder_loops::unusable_allowed_loops(member))
        .collect();
    let loops = folder_loops::find(&members);
    let found = empty_class::find(&members, &members);
    let silent = silent::find(&members);
    if unusable.is_empty() && loops.is_empty() && silent.is_empty() && found.is_empty() {
        return cargo.replace_by(&args, cwd);
    }
    let code = cargo.run(&args, cwd)?;
    for warning in &unusable {
        write!(err, "{warning}").ok();
    }
    for one in &loops {
        write!(err, "{}", one.report(&project.root)).ok();
    }
    for one in &silent {
        write!(err, "{}", one.report(&project.root)).ok();
    }
    if found.is_empty() {
        return Ok(code);
    }
    for finding in &found {
        write!(err, "{}", finding.report(&project.root, "error")).ok();
    }
    let count = found.len();
    let blocks = if count == 1 { "block" } else { "blocks" };
    writeln!(
        err,
        "error: could not lint the workspace: nothing names the class of {count} {blocks}"
    )
    .ok();
    Ok(if code == 0 { 1 } else { code })
}

/// The empty classes that were told about in watch mode. A finding is told once, however its line moves, until it is gone
/// (rule CR10).
#[derive(Default)]
struct Told(HashSet<(PathBuf, String)>);

impl Told {
    /// Takes the findings of this round and returns those that were not told in the last one.
    fn fresh(&mut self, found: Vec<Finding>) -> Vec<Finding> {
        let now: HashSet<(PathBuf, String)> = found.iter().map(Finding::key).collect();
        let fresh = found
            .into_iter()
            .filter(|finding| !self.0.contains(&finding.key()))
            .collect();
        self.0 = now;
        fresh
    }
}

/// Runs `cargo add`, once for what comes from the registry or an explicit source, and once for each package of pravel
/// that comes from a folder (rule CA2). Everything is checked before the first call. The skill of an extension of pravel
/// is copied into the application afterwards (rule AS2).
fn add(
    task: &Task,
    cargo: &Cargo,
    cwd: &Path,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<u8, String> {
    let mut project = Project::parse(&cargo.metadata(cwd, false)?)?;
    let mut package = project.select(task.app.as_deref(), cwd, false)?;
    // The version of `pravel` is known only with the dependency graph; a folder is known without it.
    if task.needs_origin()
        && !matches!(
            project.origin(package),
            Origin::Path(_) | Origin::Git { .. }
        )
    {
        project = Project::parse(&cargo.metadata(cwd, true)?)?;
        package = project.select(task.app.as_deref(), cwd, false)?;
    }
    let calls = add_calls(task, &project, package)?;
    for note in &calls.notes {
        writeln!(err, "pravel: {note}").ok();
    }
    // Cargo replaces this process at the end only when nothing is left to do after it.
    let copy = skills::may_bring_a_skill(task);
    let after = copy || skills::is_recorded(&project, package);
    let last = calls.args.len().saturating_sub(1);
    for (at, args) in calls.args.iter().enumerate() {
        if at == last && !after {
            return cargo.replace_by(args, cwd);
        }
        match cargo.run(args, cwd)? {
            0 => {}
            code => return Ok(code),
        }
    }
    if after {
        skills::after_add(cargo, cwd, task.app.as_deref(), copy, out);
    }
    Ok(0)
}

/// What `add` asks Cargo for.
#[derive(Debug, PartialEq, Eq)]
pub struct AddCalls {
    /// The arguments of each call to Cargo, in order.
    pub args: Vec<Vec<String>>,
    /// What to tell the user.
    pub notes: Vec<String>,
}

/// The folder of a package of the framework in `crates` or `extensions`: its name without the prefix. The package that
/// has only the name keeps it.
pub fn folder(package: &str) -> &str {
    package.strip_prefix("pravel-").unwrap_or(package)
}

/// The packages that live in the repository of `pravel` itself. Every other one has a repository of its own.
const FRAMEWORK: [&str; 8] = [
    "pravel",
    "pravel-cli",
    "pravel-common",
    "pravel-core",
    "pravel-macros",
    "pravel-microservices",
    "pravel-platform-axum",
    "pravel-testing",
];

/// Returns the arguments that make Cargo take the package `name` from Git, for a project whose `pravel` comes from
/// `url` at `reference`: the same repository for the framework, and the repository of the crate for an extension, which
/// is named after its folder.
pub(crate) fn git_args(name: &str, url: &str, reference: &[String]) -> Vec<String> {
    if FRAMEWORK.contains(&name) {
        let source = ["--git".to_owned(), url.to_owned()];
        return source
            .into_iter()
            .chain(reference.iter().cloned())
            .collect();
    }
    let own = env!("CARGO_PKG_REPOSITORY");
    let owner = own.rsplit_once('/').map_or(own, |(owner, _)| owner);
    vec!["--git".to_owned(), format!("{owner}/{}", folder(name))]
}

/// Finds the folder of the package `name` next to the one of `pravel` in a copy of the repository: in `crates` or in
/// `extensions`.
pub(crate) fn sibling(pravel: &Path, name: &str) -> Option<PathBuf> {
    let crates = pravel.parent()?;
    let repository = crates.parent()?;
    let folder = folder(name);
    let candidates = [
        crates.join(folder),
        repository.join("extensions").join(folder),
    ];
    candidates
        .into_iter()
        .find(|dir| dir.join("Cargo.toml").is_file())
}

/// Divides the features of `add` among the dependencies (rule CA1). With several dependencies each feature names its
/// package (`serde/derive`); a feature of a single one may omit it. Fails when a feature has no package or names one
/// that is not added.
fn features_by_package(task: &Task) -> Result<BTreeMap<String, Vec<String>>, String> {
    let names: Vec<&str> = task
        .dependencies
        .iter()
        .map(|dependency| dependency.split('@').next().unwrap_or(dependency))
        .collect();
    let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for feature in &task.features {
        let (package, own) = match (feature.split_once('/'), names.as_slice()) {
            (Some((package, own)), _) if names.contains(&package) => (package, own),
            (Some((package, _)), _) => {
                return Err(format!(
                    "the feature `{feature}` names `{package}`, which is not among the packages to add"
                ));
            }
            (None, [only]) => (*only, feature.as_str()),
            (None, _) => {
                return Err(format!(
                    "with several packages, name the package of each feature, as in `serde/{feature}`"
                ));
            }
        };
        found
            .entry(package.to_owned())
            .or_default()
            .push(own.to_owned());
    }
    Ok(found)
}

/// Chooses the calls to Cargo that add the dependencies of `task` to `package` (rule CA2): a package of pravel without
/// a version or a source of its own gets the source of the `pravel` dependency of the project, and each call gets the
/// features of its own packages. Fails when the copy of the repository has no such package or a feature has no package.
pub fn add_calls(task: &Task, project: &Project, package: &Package) -> Result<AddCalls, String> {
    let named = package.name.as_str();
    let sourced = task.passed_on.iter().any(|a| a == "--path" || a == "--git");
    let origin = project.origin(package);
    let features = features_by_package(task)?;
    let mut batch: Vec<String> = Vec::new();
    // The packages that need a call of their own: the name, how Cargo is told the source, and how the user is.
    let mut own_calls: Vec<(String, Vec<String>, String)> = Vec::new();
    let mut notes = Vec::new();
    for dependency in &task.dependencies {
        let plain = !sourced && !dependency.contains('@') && is_pravel(dependency);
        match (&origin, plain) {
            (Origin::Path(pravel), true) => {
                let dir = sibling(pravel, dependency).ok_or_else(|| {
                    format!(
                        "`{dependency}` is not in the copy of pravel the project uses ({}). Pass --path <dir>",
                        pravel.display()
                    )
                })?;
                let source = vec!["--path".to_owned(), dir.to_string_lossy().into_owned()];
                own_calls.push((dependency.clone(), source, dir.display().to_string()));
            }
            (Origin::Git { url, reference }, true) => {
                let source = git_args(dependency, url, reference);
                let shown = source.get(1).cloned().unwrap_or_default();
                own_calls.push((dependency.clone(), source, shown));
            }
            (Origin::Version(version), true) => {
                notes.push(format!(
                    "`{dependency}` at version {version}, like `pravel`"
                ));
                batch.push(format!("{dependency}@{version}"));
            }
            _ => batch.push(dependency.clone()),
        }
    }
    let base = Task {
        dependencies: Vec::new(),
        features: Vec::new(),
        ..task.clone()
    };
    let mut args = Vec::new();
    if !batch.is_empty() {
        // Cargo reads `package/feature` for several packages, and a plain feature for one. The package must be spelled
        // as it is among the packages to add, so `serde@1` has the feature `serde@1/derive`.
        let several = batch.len() > 1;
        let own: Vec<String> = batch
            .iter()
            .flat_map(|dependency| {
                let name = dependency.split('@').next().unwrap_or(dependency);
                let listed = features.get(name).into_iter().flatten();
                listed.map(move |feature| match several {
                    true => format!("{dependency}/{feature}"),
                    false => feature.clone(),
                })
            })
            .collect();
        let call = Task {
            dependencies: batch,
            features: own,
            ..base.clone()
        };
        args.push(call.cargo_args(Some(named), None));
    }
    for (dependency, source, shown) in own_calls {
        let mut call = Task {
            features: features.get(&dependency).cloned().unwrap_or_default(),
            ..base.clone()
        };
        // A folder has one package and gives its name; a repository may have several.
        if source.first().is_some_and(|option| option == "--git") {
            call.dependencies.push(dependency.clone());
        }
        call.passed_on.extend(source);
        notes.push(format!("`{dependency}` from `{shown}`, like `pravel`"));
        args.push(call.cargo_args(Some(named), None));
    }
    Ok(AddCalls { args, notes })
}

/// Whether the file of a program cannot be replaced while the program runs.
const RUNNING_IS_LOCKED: bool = cfg!(windows);

/// Waits until `program` can be written: Windows keeps the file for a moment after the process ended. Returns after
/// `GRACE` in any case; the build then reports the problem.
fn wait_until_free(program: &Path) {
    let limit = Instant::now() + GRACE;
    while Instant::now() < limit {
        match fs::OpenOptions::new().append(true).open(program) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => thread::sleep(SLICE),
            _ => return,
        }
    }
}

/// How a step of the watch loop ended.
enum Outcome {
    /// Cargo ended with this exit code.
    Done(u8),
    /// A signal came, and what was running was stopped. The exit code stands for the signal.
    Signalled(u8),
}

/// Waits for `time`, in slices, and returns early with the exit code of a signal that arrives.
fn nap(time: Duration) -> Option<u8> {
    let mut left = time;
    while !left.is_zero() {
        if let Some(code) = signals::received() {
            return Some(code);
        }
        let slice = left.min(SLICE);
        thread::sleep(slice);
        left -= slice;
    }
    signals::received()
}

/// What a watching command works on.
struct Watching<'a> {
    /// The command.
    task: &'a Task,
    /// The program that does the work.
    cargo: &'a Cargo,
    /// The packages of the project, read again when a manifest changes.
    project: Project,
    /// The name of the package the command acts on.
    name: String,
    /// The binary `start` runs.
    bin: Option<String>,
    /// The folder the command was given in.
    cwd: &'a Path,
}

/// Tells whether a changed file is a manifest or a lock file, which can change the packages.
fn is_manifest(path: &Path) -> bool {
    path.file_name()
        .is_some_and(|name| name == "Cargo.toml" || name == "Cargo.lock")
}

/// Tells whether a file is a lock file, which Cargo writes by itself.
fn is_lock(path: &Path) -> bool {
    path.file_name().is_some_and(|name| name == "Cargo.lock")
}

impl Watching<'_> {
    /// Returns the folders to watch: those of the package and of its dependencies by a path.
    fn folders(&self) -> Vec<PathBuf> {
        let package = self.project.find(&self.name);
        package
            .map(|package| self.project.folders(package))
            .unwrap_or_default()
    }

    /// Returns what else to watch for an application with a window (rule AP-C3): the folder of the page, the
    /// configuration, and the folders of capabilities and permissions.
    fn assets(&self) -> Vec<PathBuf> {
        let Some(package) = self
            .project
            .find(&self.name)
            .filter(|package| package.is_app())
        else {
            return Vec::new();
        };
        let mut assets: Vec<PathBuf> = ["capabilities", "permissions", TAURI_CONFIG]
            .iter()
            .map(|name| package.dir.join(name))
            .collect();
        assets.extend(
            package
                .window_config()
                .frontend
                .filter(|path| path.is_dir()),
        );
        assets
    }

    /// Returns the manifest and the lock file of the workspace.
    fn files(&self) -> Vec<PathBuf> {
        vec![
            self.project.root.join("Cargo.toml"),
            self.project.root.join("Cargo.lock"),
        ]
    }

    /// Returns the file that a build of the binary `bin` writes.
    fn program(&self, bin: &str) -> PathBuf {
        let profile = if self.task.release {
            "release"
        } else {
            "debug"
        };
        let file = format!("{bin}{}", std::env::consts::EXE_SUFFIX);
        self.project.target.join(profile).join(file)
    }

    /// Runs Cargo with these arguments under a guard and waits for it, or for a signal (rule CR8).
    fn guarded(&self, args: &[String]) -> Result<Outcome, String> {
        let command = self.cargo.command(args, self.cwd);
        let mut child = Running::start(command).map_err(|error| self.cargo.unavailable(&error))?;
        loop {
            match child.status() {
                Ok(Some(status)) => return Ok(Outcome::Done(exit_code(status.code()))),
                Ok(None) => {}
                Err(error) => return Err(format!("cannot wait for cargo: {error}")),
            }
            if let Some(code) = signals::received() {
                child.stop_unless(GRACE, signals::hurried);
                return Ok(Outcome::Signalled(code));
            }
            thread::sleep(SLICE);
        }
    }

    /// Reads the packages again after a manifest changed. Keeps what it had, and says so, when that fails.
    fn reload(&mut self, err: &mut dyn Write) {
        let read = self
            .cargo
            .metadata(self.cwd, true)
            .and_then(|json| Project::parse(&json));
        match read {
            Ok(project) if project.find(&self.name).is_some() => self.project = project,
            Ok(_) => {
                writeln!(err, "pravel: `{}` is no longer a package of the workspace; the files watched stay as they were", self.name).ok();
            }
            Err(error) => {
                writeln!(err, "pravel: the packages could not be read again ({error}); the files watched stay as they were").ok();
            }
        }
    }

    /// Runs the command, then again after every change (rule CR7). Returns only with a signal or an error.
    fn run(mut self, out: &mut dyn Write, err: &mut dyn Write) -> Result<u8, String> {
        signals::install()?;
        let mut looker = Looker::new(self.folders(), self.files());
        looker.set_assets(self.assets());
        let mut watcher = Watcher::new(looker.look());
        writeln!(out, "pravel: watching {} for changes", self.name).ok();
        let mut running: Option<Running> = None;
        let mut told = false;
        let mut classes = Told::default();
        loop {
            let name = self.name.clone();
            if matches!(self.task.verb, Verb::Start | Verb::Build)
                && let Some(package) = self.project.find(&name)
            {
                for finding in classes.fresh(empty_classes(&self.project, package)) {
                    write!(err, "{}", finding.report(&self.project.root, "warning")).ok();
                }
            }
            match self.task.verb {
                Verb::Start => {
                    let bin = self.bin.clone().unwrap_or_default();
                    let mut alive = running
                        .as_mut()
                        .is_some_and(|app| matches!(app.status(), Ok(None)));
                    let mut sound = true;
                    if RUNNING_IS_LOCKED && alive {
                        // The build cannot replace the running program, so the code is checked while it still runs.
                        sound = match self.guarded(&self.task.check_args(&name, &bin))? {
                            Outcome::Signalled(code) => return Ok(code),
                            Outcome::Done(code) => code == 0,
                        };
                        if sound && let Some(mut old) = running.take() {
                            writeln!(err, "pravel: stopping the application").ok();
                            old.stop_unless(GRACE, signals::hurried);
                            wait_until_free(&self.program(&bin));
                            alive = false;
                        }
                    }
                    let built = sound
                        && match self.guarded(&self.task.build_args(&name, &bin))? {
                            Outcome::Signalled(code) => return Ok(code),
                            Outcome::Done(code) => code == 0,
                        };
                    // It may have ended by itself during the build.
                    alive = alive
                        && running
                            .as_mut()
                            .is_some_and(|app| matches!(app.status(), Ok(None)));
                    match (built, alive) {
                        (true, _) => {
                            if let Some(mut old) = running.take() {
                                writeln!(err, "pravel: stopping the application").ok();
                                old.stop_unless(GRACE, signals::hurried);
                            }
                            let args = self.task.cargo_args(Some(&name), Some(&bin));
                            let app = Running::start(self.cargo.command(&args, self.cwd));
                            running = Some(
                                app.map_err(|e| format!("cannot start the application: {e}"))?,
                            );
                            told = false;
                        }
                        (false, true) => {
                            writeln!(
                                err,
                                "pravel: the build failed; the application keeps running"
                            )
                            .ok();
                        }
                        (false, false) => {
                            writeln!(err, "pravel: the build failed; waiting for a change").ok();
                        }
                    }
                }
                verb => {
                    let code = match self.guarded(&self.task.cargo_args(Some(&name), None))? {
                        Outcome::Signalled(code) => return Ok(code),
                        Outcome::Done(code) => code,
                    };
                    let how = if code == 0 { "succeeded" } else { "failed" };
                    writeln!(err, "pravel: {} {how}; waiting for a change", verb.name()).ok();
                }
            }
            // Cargo writes the lock file by itself; that is no change of the user's.
            watcher.accept(&looker.look(), is_lock);
            let changed = loop {
                if let Some(code) = nap(POLL) {
                    return Ok(code);
                }
                if let Some(app) = running.as_mut()
                    && let (false, Ok(Some(status))) = (told, app.status())
                {
                    let how = describe(status);
                    writeln!(err, "pravel: the application {how}; waiting for a change").ok();
                    told = true;
                }
                if watcher.changed(&looker.look()) {
                    let changed = watcher.settle(
                        || looker.look(),
                        || {
                            nap(POLL);
                        },
                    );
                    if let Some(code) = signals::received() {
                        return Ok(code);
                    }
                    break changed;
                }
            };
            let first = changed
                .first()
                .map(|path| path.strip_prefix(&self.project.root).unwrap_or(path));
            if let Some(first) = first {
                writeln!(
                    err,
                    "pravel: {} changed ({} file(s)); building",
                    first.display(),
                    changed.len()
                )
                .ok();
            }
            let configured = changed.iter().any(|path| path.ends_with(TAURI_CONFIG));
            if configured || changed.iter().any(|path| is_manifest(path)) {
                self.reload(err);
                looker.set_folders(self.folders());
                looker.set_assets(self.assets());
                watcher.reset(looker.look());
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::project::fixture;

    /// CR10: in watch mode a finding is told once, also when its line moves, and again after it was gone.
    #[test]
    fn cr10_b_a_finding_is_told_once() {
        let finding = |line| Finding {
            file: PathBuf::from("src/a.rs"),
            line,
            column: 6,
            class: "Userz".to_owned(),
        };
        let mut told = Told::default();
        assert_eq!(told.fresh(vec![finding(3)]).len(), 1);
        assert!(told.fresh(vec![finding(3)]).is_empty());
        assert!(told.fresh(vec![finding(9)]).is_empty());
        assert!(told.fresh(Vec::new()).is_empty());
        assert_eq!(told.fresh(vec![finding(9)]).len(), 1);
    }

    /// Reads the arguments of `add`.
    fn add_task(args: &[&str]) -> Task {
        match Task::parse(Verb::Add, args) {
            Ok(Parsed::Task(task)) => *task,
            other => panic!("not a task: {other:?}"),
        }
    }

    /// Returns the calls `add` makes in a project whose `pravel` comes from `pravel`.
    fn calls(pravel: &str, args: &[&str]) -> Result<AddCalls, String> {
        let project = Project::parse(&fixture(pravel)).unwrap();
        let package = project.select(Some("app"), Path::new("/w"), false)?;
        add_calls(&add_task(args), &project, package)
    }

    /// CA2: with a version, a package of pravel gets the version of `pravel`, and the others stay as they are.
    #[test]
    fn ca2_b_the_version_of_pravel() {
        let calls = calls(
            "registry",
            &["pravel-websockets", "serde@1", "pravel-testing@0.5.0"],
        )
        .unwrap();
        let expected = "add -p app pravel-websockets@0.6.0 serde@1 pravel-testing@0.5.0";
        assert_eq!(
            calls.args,
            [expected.split(' ').map(str::to_owned).collect::<Vec<_>>()]
        );
        assert_eq!(calls.notes.len(), 1);
    }

    /// CA2: with a path, each package of pravel comes from its folder in the copy of the repository, in one call of
    /// its own; the packages of other crates are added together.
    #[test]
    fn ca2_c_the_folder_of_pravel() {
        let repository = std::env::temp_dir().join(format!("pravel-ca2-c-{}", std::process::id()));
        fs::remove_dir_all(&repository).ok();
        for dir in ["crates/pravel", "crates/testing", "extensions/websockets"] {
            fs::create_dir_all(repository.join(dir)).unwrap();
            fs::write(repository.join(dir).join("Cargo.toml"), "").unwrap();
        }
        let folder = repository.join("crates/pravel");
        let folder = folder.to_str().unwrap();
        let calls = calls(
            folder,
            &["serde", "pravel-websockets", "pravel-testing", "--dev"],
        )
        .unwrap();
        let line = |at: usize| calls.args[at].join(" ");
        assert_eq!(calls.args.len(), 3);
        assert_eq!(line(0), "add -p app serde --dev");
        let websockets = repository.join("extensions").join("websockets");
        assert_eq!(
            line(1),
            format!("add -p app --dev --path {}", websockets.display())
        );
        let testing = repository.join("crates").join("testing");
        assert_eq!(
            line(2),
            format!("add -p app --dev --path {}", testing.display())
        );
        let missing = calls_error(folder, &["pravel-nothing"]);
        assert!(
            missing.starts_with("`pravel-nothing` is not in the copy of pravel the project uses"),
            "{missing}"
        );
        fs::remove_dir_all(&repository).ok();
    }

    /// Returns the error of `add` for a project whose `pravel` is in `folder`.
    fn calls_error(folder: &str, args: &[&str]) -> String {
        calls(folder, args).unwrap_err()
    }

    /// CA2: with Git, a package of the framework comes from the repository and the commit of `pravel`, and an extension
    /// from its own repository.
    #[test]
    fn ca2_f_the_repositories() {
        let calls = calls(
            "git+https://github.com/praveldev/pravel?branch=next",
            &["pravel-testing", "pravel-cache", "serde", "--dev"],
        )
        .unwrap();
        let lines: Vec<String> = calls.args.iter().map(|call| call.join(" ")).collect();
        assert_eq!(
            lines,
            [
                "add -p app serde --dev",
                "add -p app pravel-testing --dev --git https://github.com/praveldev/pravel --branch next",
                "add -p app pravel-cache --dev --git https://github.com/praveldev/cache",
            ]
        );
        assert_eq!(calls.notes.len(), 2);
    }

    /// CA2: an explicit source, an explicit version and a project without `pravel` leave the names as they are.
    #[test]
    fn ca2_d_explicit_sources_win() {
        let as_is = |pravel: &str, args: &[&str]| calls(pravel, args).unwrap().args[0].join(" ");
        assert_eq!(
            as_is("registry", &["pravel-websockets", "--path", "/x"]),
            "add -p app pravel-websockets --path /x"
        );
        assert_eq!(
            as_is("registry", &["pravel-websockets@0.5.1"]),
            "add -p app pravel-websockets@0.5.1"
        );
        assert_eq!(
            as_is("", &["pravel-websockets"]),
            "add -p app pravel-websockets"
        );
    }

    /// CA1: with several packages each call gets only its own features, and nothing is asked of Cargo when one has no
    /// package.
    #[test]
    fn ca1_b_features_go_to_their_packages() {
        let repository = std::env::temp_dir().join(format!("pravel-ca1-b-{}", std::process::id()));
        fs::remove_dir_all(&repository).ok();
        for dir in ["crates/pravel", "extensions/websockets"] {
            fs::create_dir_all(repository.join(dir)).unwrap();
            fs::write(repository.join(dir).join("Cargo.toml"), "").unwrap();
        }
        let folder = repository.join("crates/pravel");
        let folder = folder.to_str().unwrap();
        let args = |list: &[&str]| {
            calls(folder, list).map(|calls| {
                calls
                    .args
                    .iter()
                    .map(|call| call.join(" "))
                    .collect::<Vec<_>>()
            })
        };
        let path = repository.join("extensions").join("websockets");
        let path = path.display();
        let found = args(&[
            "pravel-websockets",
            "serde",
            "tokio",
            "-F",
            "serde/derive,tokio/full,pravel-websockets/tls",
        ])
        .unwrap();
        assert_eq!(
            found,
            [
                "add -p app serde tokio --features serde/derive,tokio/full".to_owned(),
                format!("add -p app --features tls --path {path}"),
            ]
        );
        let found = args(&["serde", "-F", "derive"]).unwrap();
        assert_eq!(found, ["add -p app serde --features derive"]);
        let found = args(&["serde@1", "-F", "serde/derive"]).unwrap();
        assert_eq!(found, ["add -p app serde@1 --features derive"]);
        let found = args(&["pravel-websockets", "-F", "tls"]).unwrap();
        assert_eq!(found, [format!("add -p app --features tls --path {path}")]);
        let error = args(&["serde", "tokio", "-F", "derive"]).unwrap_err();
        assert_eq!(
            error,
            "with several packages, name the package of each feature, as in `serde/derive`"
        );
        let error = args(&["serde", "tokio", "-F", "other/x"]).unwrap_err();
        assert_eq!(
            error,
            "the feature `other/x` names `other`, which is not among the packages to add"
        );
        fs::remove_dir_all(&repository).ok();
    }

    /// CA1: with several packages a feature names its package as Cargo gets it, with the version the user wrote or the
    /// one of `pravel`; a single package has plain features.
    #[test]
    fn ca1_c_features_name_the_package_with_its_version() {
        let line = |args: &[&str]| calls("registry", args).unwrap().args[0].join(" ");
        assert_eq!(
            line(&["serde@1", "uuid", "-F", "serde/derive,uuid/v4"]),
            "add -p app serde@1 uuid --features serde@1/derive,uuid/v4"
        );
        assert_eq!(
            line(&[
                "pravel-orm",
                "serde",
                "-F",
                "pravel-orm/sqlite,serde/derive"
            ]),
            "add -p app pravel-orm@0.6.0 serde --features pravel-orm@0.6.0/sqlite,serde/derive"
        );
        assert_eq!(
            line(&["pravel-orm", "-F", "pravel-orm/sqlite"]),
            "add -p app pravel-orm@0.6.0 --features sqlite"
        );
    }
}
