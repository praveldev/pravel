//! An application with a window: the recipe of `pravel add app`, and the tool of Tauri that `start` and
//! `build desktop` run (section 6 of the design of `pravel-app`).

use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Stdio,
};

use crate::{
    app_templates as files,
    cargo::Cargo,
    commands::{Step, plan_dependent_edit, plan_edit, refuse_clash},
    edit,
    manifest::Manifest,
    plan::{Plan, shown},
    project::{Origin, Package, Project, TAURI_CONFIG},
    skills,
    task::{Task, Verb},
    templates, tool,
};

/// What to say when the tool of Tauri is missing or too old (rule AP-C7).
const NO_TOOL: &str =
    "this needs the tool of Tauri 2: cargo install tauri-cli --version \"^2\" --locked";

/// The system packages Tauri needs.
const PREREQUISITES: &str = "https://v2.tauri.app/start/prerequisites/";

/// Tells whether a name given to `add` means the recipe of an application with a window.
fn is_recipe(dependency: &str) -> bool {
    matches!(dependency.split('@').next(), Some("app" | "pravel-app"))
}

/// Tells whether `add` asks for the recipe. Fails when it comes with other packages or with options that only mean
/// something to `cargo add`.
pub fn requested(task: &Task) -> Result<bool, String> {
    if task.verb != Verb::Add || !task.dependencies.iter().any(|name| is_recipe(name)) {
        return Ok(false);
    }
    let refused = task
        .passed_on
        .iter()
        .find(|a| {
            matches!(
                a.as_str(),
                "--optional" | "--rename" | "--no-default-features"
            )
        })
        .map(String::as_str)
        .or(task.flag.then_some("--dev"))
        .or((!task.features.is_empty()).then_some("--features"));
    if task.dependencies.len() > 1 {
        return Err(
            "`app` is added on its own: run `pravel add app`, then add the others".to_owned(),
        );
    }
    match refused {
        Some(option) => Err(format!("`pravel add app` does not take `{option}`")),
        None => Ok(true),
    }
}

/// Returns the value that follows `option` among the options of `add`.
fn passed<'a>(task: &'a Task, option: &str) -> Option<&'a str> {
    let mut options = task.passed_on.iter();
    options.find(|a| *a == option)?;
    options.next().map(String::as_str)
}

/// Writes a path as a TOML literal string. Fails when it holds a quote or a line break.
fn literal(path: &Path) -> Result<String, String> {
    let text = path
        .to_str()
        .ok_or_else(|| format!("the path `{}` is not valid UTF-8", path.display()))?;
    match text.contains(['\'', '\n']) {
        true => Err(format!(
            "the path `{text}` contains a quote or a line break, which cannot be written here"
        )),
        false => Ok(format!("'{text}'")),
    }
}

/// Returns the keys that say where Cargo takes `pravel-app` from: what the user passed, else the source of the
/// `pravel` dependency (rule CA2).
fn source(task: &Task, project: &Project, package: &Package, cwd: &Path) -> Result<String, String> {
    let version = task.dependencies.iter().find_map(|d| d.split_once('@'));
    if let Some(folder) = passed(task, "--path") {
        let folder = crate::commands::absolute(&cwd.join(folder))
            .ok()
            .filter(|folder| folder.join("Cargo.toml").is_file())
            .ok_or_else(|| format!("there is no package in `{folder}`"))?;
        return Ok(format!("path = {}", literal(&folder)?));
    }
    if let Some(url) = passed(task, "--git") {
        let mut keys = format!("git = \"{url}\"");
        for key in ["branch", "tag", "rev"] {
            if let Some(value) = passed(task, &format!("--{key}")) {
                keys.push_str(&format!(", {key} = \"{value}\""));
            }
        }
        return Ok(keys);
    }
    if let Some((_, version)) = version {
        return Ok(format!("version = \"{version}\""));
    }
    Ok(match project.origin(package) {
        Origin::Path(pravel) => {
            let folder = tool::sibling(&pravel, "pravel-app").ok_or_else(|| {
                format!(
                    "`pravel-app` is not in the copy of pravel the project uses ({}). Pass --path <dir>",
                    pravel.display()
                )
            })?;
            format!("path = {}", literal(&folder)?)
        }
        Origin::Git { url, reference } => {
            let args = tool::git_args("pravel-app", &url, &reference);
            format!("git = \"{}\"", args.get(1).map_or("", String::as_str))
        }
        Origin::Version(version) => format!("version = \"={version}\""),
        Origin::Other => format!("version = \"={}\"", env!("CARGO_PKG_VERSION")),
    })
}

/// Reads a file of the package; `None` when it does not exist. Fails for any other reason.
fn read(package: &Package, file: &str) -> Result<Option<String>, String> {
    match fs::read_to_string(package.dir.join(file)) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(format!("cannot read `{file}`: {error}")),
    }
}

/// Plans the tables of `Cargo.toml`. What exists is left alone; what cannot be added safely is told. Returns whether
/// the manifest has, after the plan, the feature `desktop` and the binary that needs it.
fn plan_manifest(
    plan: &mut Plan,
    project: Option<(&Task, &Project, &Path)>,
    package: &Package,
    text: &str,
) -> Result<bool, String> {
    let mut manifest = Manifest::new(text);
    let mut dependencies = Vec::new();
    if manifest.dependency("pravel-app").is_none()
        && let Some((task, project, cwd)) = project
    {
        let source = source(task, project, package, cwd)?;
        dependencies.push(format!(
            "pravel-app = {{ {source}, default-features = false }}"
        ));
    }
    let tauri = manifest.dependency("tauri");
    if tauri.is_none() {
        dependencies.push(
            "tauri = { version = \"2.13\", default-features = false, features = [\"wry\", \"x11\"], optional = true }"
                .to_owned(),
        );
    }
    if !dependencies.is_empty() {
        manifest.add("dependencies", &dependencies);
    }
    if manifest
        .dependency_of("build-dependencies", "tauri-build")
        .is_none()
    {
        manifest.add("build-dependencies", &["tauri-build = \"2\"".to_owned()]);
    }
    let features = [
        "default = [\"desktop\"]".to_owned(),
        "desktop = [\"pravel-app/desktop\", \"dep:tauri\"]".to_owned(),
    ];
    let bin = [
        format!("name = \"{}\"", package.name),
        "path = \"src/main.rs\"".to_owned(),
        "required-features = [\"desktop\"]".to_owned(),
    ];
    let declared = manifest.feature("desktop").is_some();
    let mut desktop = declared
        && manifest
            .feature("default")
            .is_some_and(|value| value.contains("\"desktop\""));
    if !manifest.has_features() && tauri != Some(false) {
        manifest.append("[features]", &features);
        desktop = true;
    } else if !desktop {
        // `dep:tauri` of a dependency that is not optional is a manifest that Cargo refuses.
        let optional = match tauri {
            Some(false) => "add `optional = true` to `tauri` in Cargo.toml, and ",
            _ => "",
        };
        plan.note(format!(
            "not changed: the features of Cargo.toml. Do this yourself: {optional}add to `[features]`:\n    {}",
            features.join("\n    ")
        ));
    }
    let bins = manifest.bins();
    let required = bins
        .iter()
        .flatten()
        .any(|value| value.contains("\"desktop\""));
    let added = bins.is_empty() && (desktop || declared);
    if added {
        manifest.append("[[bin]]", &bin);
    } else if !required {
        plan.note(format!(
            "not changed: the binary in Cargo.toml needs the feature `desktop`. Add this yourself:\n    [[bin]]\n    {}",
            bin.join("\n    ")
        ));
    }
    if manifest.text() != text {
        plan.edit("Cargo.toml", manifest.text().to_owned());
    }
    Ok(desktop && (added || required))
}

/// Plans `src/app_commands.rs` and its two registrations.
fn plan_commands(plan: &mut Plan, package: &Package) -> Result<(), String> {
    let file = "src/app_commands.rs";
    match read(package, file)? {
        None => plan.create(file, files::app_commands_rs()),
        Some(text) if edit::declares(&text, "AppCommands") => {}
        Some(_) => {
            plan.note(format!(
                "not registered: {file} exists and declares no `AppCommands`"
            ));
            return Ok(());
        }
    }
    let import = "crate::app_commands::AppCommands";
    refuse_clash(
        &package.dir,
        "src/app_module.rs",
        "AppCommands",
        import,
        "controller",
    )
    .map_err(|_| {
        "`src/app_module.rs` has another `AppCommands` already. Nothing was changed".to_owned()
    })?;
    let listed = plan_edit(
        plan,
        &package.dir,
        "src/lib.rs",
        &[Step::Item("pub mod app_commands;".to_owned())],
    );
    let register = [
        Step::Item(format!("use {import};")),
        Step::Entry {
            key: "controllers",
            class: "AppCommands".to_owned(),
        },
    ];
    plan_dependent_edit(
        plan,
        &package.dir,
        "src/app_module.rs",
        &register,
        ("src/lib.rs", listed),
    );
    Ok(())
}

/// Plans `src/main.rs`: replaced only when it is the one `pravel new` wrote (with either line end), and only when the
/// manifest is ready for the window, which `#[pravel_app::main]` needs.
fn plan_main(plan: &mut Plan, package: &Package, ready: bool) -> Result<(), String> {
    let library = package
        .targets
        .iter()
        .find(|target| target.kinds.iter().any(|kind| kind.ends_with("lib")));
    let krate = library
        .map_or(&package.name, |target| &target.name)
        .replace('-', "_");
    let window = files::main_rs(&krate, &package.name);
    let current = read(package, "src/main.rs")?;
    let windowed = |text: &String| text.contains("pravel_app::main") || text.contains("DesktopApp");
    if !ready {
        if !current.as_ref().is_some_and(windowed) {
            plan.note(format!(
                "not changed: src/main.rs depends on Cargo.toml, which was not changed. After the lines above, write it like this:\n\n{window}"
            ));
        }
        return Ok(());
    }
    match current {
        None => plan.create("src/main.rs", window),
        Some(text) if text.replace("\r\n", "\n") == templates::main_rs(&krate) => {
            plan.edit("src/main.rs", window);
        }
        Some(text) if windowed(&text) => {}
        Some(_) => plan.note(format!(
            "not changed: src/main.rs is not the file of `pravel new`. To open the window, write it like this:\n\n{window}"
        )),
    }
    Ok(())
}

/// Returns the identifier of a new application. Tauri allows letters, digits, `-` and `.`.
fn identifier(package: &str) -> String {
    format!("com.example.{}", package.replace('_', "-"))
}

/// Plans every file of the recipe. `origin` is what says where `pravel-app` comes from, when it is not there yet.
fn plan_recipe(
    origin: Option<(&Task, &Project, &Path)>,
    package: &Package,
) -> Result<Plan, String> {
    let mut plan = Plan::default();
    let manifest = read(package, "Cargo.toml")?
        .ok_or_else(|| "there is no `Cargo.toml` in the package".to_owned())?;
    let ready = plan_manifest(&mut plan, origin, package, &manifest)?;
    let name = &package.name;
    let new_files: [(&str, Vec<u8>); 7] = [
        ("build.rs", files::build_rs().into()),
        (
            TAURI_CONFIG,
            files::tauri_conf(name, &package.version, &identifier(name)).into(),
        ),
        ("capabilities/default.json", files::capability().into()),
        ("icons/icon.png", files::ICON_PNG.to_vec()),
        ("icons/icon.ico", files::ICON_ICO.to_vec()),
        ("ui/index.html", files::index_html(name).into()),
        ("ui/app.js", files::app_js().into()),
    ];
    for (file, content) in new_files {
        if package.dir.join(file).symlink_metadata().is_err() {
            plan.create(file, content);
        } else if file == "build.rs"
            && !read(package, file)?.is_some_and(|text| text.contains("tauri_build"))
        {
            plan.note(
                "not changed: build.rs exists. Call `tauri_build::build()` in it when `CARGO_FEATURE_DESKTOP` is set, and print `cargo:rerun-if-changed=ui`"
                    .to_owned(),
            );
        }
    }
    plan_commands(&mut plan, package)?;
    plan_main(&mut plan, package, ready)?;
    let ignored = files::IGNORED;
    match read(package, ".gitignore")? {
        None => plan.create(".gitignore", format!("{ignored}\n")),
        Some(text) if text.lines().any(|line| line.trim() == ignored) => {}
        Some(mut text) => {
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(ignored);
            text.push('\n');
            plan.edit(".gitignore", text);
        }
    }
    Ok(plan)
}

/// Writes the plan, then asks Cargo to resolve the project. When Cargo refuses, every file is put back as it was, the
/// lock file included, and the error has Cargo's reason.
fn apply_resolved(
    plan: &Plan,
    cargo: &Cargo,
    project: &Project,
    package: &Package,
    out: &mut dyn Write,
) -> Result<(), String> {
    let lock = project.root.join("Cargo.lock");
    let before = match fs::read(&lock) {
        Ok(content) => Some(content),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
        Err(error) => return Err(format!("cannot read `Cargo.lock`: {error}")),
    };
    let done = plan.apply(&package.dir)?;
    writeln!(out, "pravel: asking Cargo to resolve the dependencies").ok();
    out.flush().ok();
    let Err(reason) = cargo.metadata(&package.dir, true) else {
        return Ok(());
    };
    done.undo();
    let restored = match before {
        Some(content) => fs::write(&lock, content),
        None => match fs::remove_file(&lock) {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            other => other,
        },
    };
    let undone = match restored {
        Ok(()) => "Nothing was changed".to_owned(),
        Err(error) => format!("The files were put back, but not `Cargo.lock`: {error}"),
    };
    Err(format!(
        "Cargo cannot resolve the project with these changes. {undone}. Cargo said:\n{reason}"
    ))
}

/// Runs `pravel add app`: plans everything, then writes it. No file of the user is overwritten, and a second run adds
/// only what is missing.
pub fn add(task: &Task, cargo: &Cargo, cwd: &Path, out: &mut dyn Write) -> Result<u8, String> {
    let mut project = Project::parse(&cargo.metadata(cwd, false)?)?;
    let mut package = project.select(task.app.as_deref(), cwd, false)?;
    let uses = |package: &Package, name: &str| package.dependencies.iter().any(|d| d.0 == name);
    if !uses(package, "pravel") {
        return Err(format!(
            "`{}` does not depend on `pravel`: `add app` needs a pravel application",
            package.name
        ));
    }
    let missing = !package.is_app();
    let sourced = task.passed_on.iter().any(|a| a == "--path" || a == "--git")
        || task.dependencies.iter().any(|d| d.contains('@'));
    // The version of `pravel` is known only with the dependency graph; a folder or a repository is known without it.
    if missing
        && !sourced
        && !matches!(
            project.origin(package),
            Origin::Path(_) | Origin::Git { .. }
        )
    {
        project = Project::parse(&cargo.metadata(cwd, true)?)?;
        package = project.select(task.app.as_deref(), cwd, false)?;
    }
    let plan = plan_recipe(Some((task, &project, cwd)), package)?;
    if !plan.creates().is_empty() || !plan.edits().is_empty() {
        apply_resolved(&plan, cargo, &project, package, out)?;
    }
    for (path, _) in plan.creates() {
        writeln!(out, "created  {}", shown(path)).ok();
    }
    for (path, _) in plan.edits() {
        writeln!(out, "updated  {}", shown(path)).ok();
    }
    for note in plan.notes() {
        writeln!(out, "{note}").ok();
    }
    skills::after_add(cargo, cwd, task.app.as_deref(), true, out);
    writeln!(out, "\nNext steps:").ok();
    let configured = plan
        .creates()
        .iter()
        .any(|(path, _)| path == Path::new(TAURI_CONFIG));
    if configured {
        writeln!(
            out,
            "  change `identifier` in {TAURI_CONFIG}; it is now `{}`",
            identifier(&package.name)
        )
        .ok();
    }
    writeln!(
        out,
        "  on Linux, install the system packages first: {PREREQUISITES}\n  pravel start"
    )
    .ok();
    Ok(0)
}

/// Fails unless `cargo tauri` is there in a version 2 (rule AP-C7). Nothing is installed.
pub fn check_tool(cargo: &Cargo, dir: &Path) -> Result<(), String> {
    let args = ["tauri".to_owned(), "--version".to_owned()];
    let output = cargo
        .command(&args, dir)
        .stdin(Stdio::null())
        .output()
        .map_err(|error| cargo.unavailable(&error))?;
    let printed = String::from_utf8_lossy(&output.stdout);
    let version = printed.split_whitespace().last().unwrap_or_default();
    match output.status.success() && version.starts_with("2.") {
        true => Ok(()),
        false => Err(NO_TOOL.to_owned()),
    }
}

/// Returns `--features` as the tool of Tauri takes it.
fn features(task: &Task) -> Vec<String> {
    match task.features.is_empty() {
        true => Vec::new(),
        false => vec!["--features".to_owned(), task.features.join(",")],
    }
}

/// Returns the arguments of `cargo tauri dev` for `start` (rule AP-C2). The binary and the arguments of the
/// application go through the tool to `cargo run` and the program.
pub fn dev_args(task: &Task) -> Vec<String> {
    let mut args = vec!["tauri".to_owned(), "dev".to_owned()];
    if task.release {
        args.push("--release".to_owned());
    }
    args.extend(features(task));
    if task.bin.is_some() || !task.rest.is_empty() {
        args.push("--".to_owned());
        if let Some(bin) = &task.bin {
            args.extend(["--bin".to_owned(), bin.clone()]);
        }
        if !task.rest.is_empty() {
            args.push("--".to_owned());
            args.extend(task.rest.iter().cloned());
        }
    }
    args
}

/// Returns the folder where `cargo tauri build` with these arguments puts its installers, or the program when no
/// installers are asked for.
fn output_folder(target: &Path, args: &[String]) -> (&'static str, PathBuf) {
    let mut folder = target.to_path_buf();
    let mut words = args.iter();
    let mut debug = false;
    let mut bundled = true;
    while let Some(word) = words.next() {
        match word.as_str() {
            "--debug" | "-d" => debug = true,
            "--no-bundle" => bundled = false,
            "--target" | "-t" => folder.extend(words.next()),
            other => folder.extend(other.strip_prefix("--target=")),
        }
    }
    folder.push(if debug { "debug" } else { "release" });
    if bundled {
        folder.push("bundle");
        return ("the installers are", folder);
    }
    ("the program is", folder)
}

/// Runs `pravel build <target>`: `desktop` builds installers with the tool of Tauri (rule AP-C4), `mobile` is not there
/// yet (rule AP-C6).
pub fn build_target(
    target: &str,
    task: &Task,
    cargo: &Cargo,
    project: &Project,
    cwd: &Path,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> Result<u8, String> {
    if target != "desktop" {
        return Err(format!("the target `{target}` is not available yet"));
    }
    if task.watch {
        return Err("`pravel build desktop` does not take `--watch`".to_owned());
    }
    let package = project.select(task.second.as_deref(), cwd, false)?;
    if !package.dir.join(TAURI_CONFIG).is_file() {
        return Err(format!(
            "no `{TAURI_CONFIG}` in {}: run `pravel add app`",
            package.name
        ));
    }
    check_tool(cargo, &package.dir)?;
    tool::warn_about_empty_classes(project, package, err);
    err.flush().ok();
    let mut args = vec!["tauri".to_owned(), "build".to_owned()];
    args.extend(features(task));
    args.extend(task.rest.iter().cloned());
    let code = cargo.run(&args, &package.dir)?;
    if code == 0 {
        let (what, folder) = output_folder(&project.target, &task.rest);
        writeln!(out, "pravel: {what} in {}", folder.display()).ok();
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::Parsed;

    /// Reads the arguments of a command, which must be valid.
    fn task(verb: Verb, args: &[&str]) -> Task {
        match Task::parse(verb, args) {
            Ok(Parsed::Task(task)) => *task,
            other => panic!("not a task: {other:?}"),
        }
    }

    /// `app` and `pravel-app` are the recipe, on their own and without the options of `cargo add`.
    #[test]
    fn the_names_of_the_recipe() {
        for name in ["app", "pravel-app", "pravel-app@0.1.0"] {
            assert_eq!(requested(&task(Verb::Add, &[name])), Ok(true), "{name}");
        }
        assert_eq!(requested(&task(Verb::Add, &["serde"])), Ok(false));
        assert_eq!(requested(&task(Verb::Remove, &["pravel-app"])), Ok(false));
        assert!(requested(&task(Verb::Add, &["app", "serde"])).is_err());
        for args in [
            &["app", "-D"][..],
            &["app", "-F", "x"],
            &["app", "--optional"],
        ] {
            assert!(requested(&task(Verb::Add, args)).is_err(), "{args:?}");
        }
    }

    /// The arguments of `tauri dev`, and the folder of what `tauri build` makes.
    #[test]
    fn the_arguments_of_the_tool() {
        let start = task(
            Verb::Start,
            &["--release", "-F", "a", "--bin", "b", "--", "--port"],
        );
        assert_eq!(
            dev_args(&start).join(" "),
            "tauri dev --release --features a -- --bin b -- --port"
        );
        assert_eq!(dev_args(&task(Verb::Start, &[])).join(" "), "tauri dev");
        let folder = |args: &[&str]| {
            let args: Vec<String> = args.iter().map(|a| (*a).to_owned()).collect();
            output_folder(Path::new("t"), &args).1
        };
        assert_eq!(folder(&[]), Path::new("t/release/bundle"));
        assert_eq!(folder(&["--debug"]), Path::new("t/debug/bundle"));
        assert_eq!(
            folder(&["--target", "x", "--no-bundle"]),
            Path::new("t/x/release")
        );
    }
}
