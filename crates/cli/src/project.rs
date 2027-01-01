//! The packages of a project, read from the output of `cargo metadata`, and the choice of one of them (rules CR2, CR3).

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use serde_json::Value;

/// A target of a package: a library, a binary, a test, an example or a benchmark.
#[derive(Debug, Clone)]
pub struct Target {
    /// What Cargo calls its kinds: `lib`, `bin`, `test`, `example`, `bench`, `custom-build`, ...
    pub kinds: Vec<String>,
    /// The name of the target, as the crate is called.
    pub name: String,
    /// The root file of the target.
    pub root: PathBuf,
}

/// A dependency that the manifest of a package names, under its own name and for every platform: not renamed, not
/// optional, not for one target only and not for the build script.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Requirement {
    /// The name of the package.
    pub name: String,
    /// The features that the manifest turns on, those of the workspace included.
    pub features: Vec<String>,
    /// The version requirement, such as `^0.3.0`, of a dependency from a registry. `None` for a path or Git one.
    pub registry_version: Option<String>,
    /// Whether it is in `[dev-dependencies]`.
    pub is_dev: bool,
}

/// A package whose sources are on this machine: a member of the workspace or a dependency by path.
#[derive(Debug, Clone)]
pub struct Package {
    /// The name in `Cargo.toml`.
    pub name: String,
    /// The version in `Cargo.toml`.
    pub version: String,
    /// The folder of `Cargo.toml`.
    pub dir: PathBuf,
    /// The names of its binaries.
    pub bins: Vec<String>,
    /// Its targets that have a root file.
    pub targets: Vec<Target>,
    /// The `default-run` of the package.
    pub default_run: Option<String>,
    /// The value of `allowed-loops` in `[package.metadata.pravel]`, `None` without one.
    pub allowed_loops: Option<Value>,
    /// Whether the workspace has it as a member.
    pub member: bool,
    /// The identifier Cargo gives it.
    id: String,
    /// The identifiers of the local packages it depends on.
    deps: Vec<String>,
    /// Its dependencies as written in its manifest: the name, and the folder for a dependency by path.
    pub dependencies: Vec<(String, Option<PathBuf>)>,
    /// The dependencies that code of the package can name by their own names.
    pub requirements: Vec<Requirement>,
    /// The Git source of its `pravel` dependency, as Cargo writes it after `git+`.
    git: Option<String>,
}

/// The file that configures the window of an application.
pub const TAURI_CONFIG: &str = "tauri.conf.json";

/// What `start` and the watcher read from [`TAURI_CONFIG`].
#[derive(Debug, Default, PartialEq, Eq)]
pub struct WindowConfig {
    /// Whether `build.devUrl` names a server of the page.
    pub dev_url: bool,
    /// The folder or address `build.frontendDist` names, taken from the folder of the package.
    pub frontend: Option<PathBuf>,
}

impl Package {
    /// Tells whether the package is an application with a window: it depends on `pravel-app` (rule AP-C1).
    pub fn is_app(&self) -> bool {
        self.dependencies
            .iter()
            .any(|(name, _)| name == "pravel-app")
    }

    /// Reads `tauri.conf.json`. Without the file, or when it is not JSON, nothing is set: the build reports what is
    /// wrong with it.
    pub fn window_config(&self) -> WindowConfig {
        let value: Value = fs::read_to_string(self.dir.join(TAURI_CONFIG))
            .ok()
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default();
        let text = |pointer: &str| value.pointer(pointer).and_then(Value::as_str);
        WindowConfig {
            dev_url: text("/build/devUrl").is_some_and(|url| !url.is_empty()),
            frontend: text("/build/frontendDist")
                .filter(|folder| !folder.is_empty() && !folder.contains("://"))
                .map(|folder| self.dir.join(folder)),
        }
    }
}

/// Where a package of pravel comes from.
#[derive(Debug, PartialEq, Eq)]
pub enum Origin {
    /// A folder of a copy of the repository.
    Path(PathBuf),
    /// A version of the registry.
    Version(String),
    /// A Git repository: its URL, and the arguments of `cargo add` that choose the same commit.
    Git {
        /// The URL, without the branch, the tag or the revision.
        url: String,
        /// `--branch`, `--tag` or `--rev` with its value, or nothing.
        reference: Vec<String>,
    },
    /// Anything else, such as no dependency on pravel at all.
    Other,
}

/// Reads the targets of a package that say where their root file is.
fn read_targets(package: &Value) -> Vec<Target> {
    let listed = package.get("targets").and_then(Value::as_array);
    let text = |value: &Value, key: &str| value.get(key).and_then(Value::as_str).map(str::to_owned);
    listed
        .into_iter()
        .flatten()
        .filter_map(|target| {
            let kinds = target.get("kind").and_then(Value::as_array)?;
            Some(Target {
                kinds: kinds
                    .iter()
                    .filter_map(|kind| kind.as_str().map(str::to_owned))
                    .collect(),
                name: text(target, "name")?,
                root: PathBuf::from(text(target, "src_path")?),
            })
        })
        .collect()
}

/// Reads the dependencies a package declares.
fn declared(package: &Value) -> Vec<(String, Option<PathBuf>)> {
    let listed = package.get("dependencies").and_then(Value::as_array);
    let name = |dep: &Value| dep.get("name").and_then(Value::as_str).map(str::to_owned);
    let path = |dep: &Value| dep.get("path").and_then(Value::as_str).map(PathBuf::from);
    listed
        .into_iter()
        .flatten()
        .filter_map(|dep| Some((name(dep)?, path(dep))))
        .collect()
}

/// Reads the dependencies of a package that are [`Requirement`]s.
fn requirements(package: &Value) -> Vec<Requirement> {
    let listed = package.get("dependencies").and_then(Value::as_array);
    let is_set = |dep: &Value, key: &str| dep.get(key).is_some_and(|value| !value.is_null());
    listed
        .into_iter()
        .flatten()
        .filter(|dep| !is_set(dep, "rename") && !is_set(dep, "target"))
        .filter(|dep| dep.get("optional") != Some(&Value::Bool(true)))
        .filter(|dep| dep.get("kind") != Some(&Value::from("build")))
        .filter_map(|dep| {
            let features = dep.get("features").and_then(Value::as_array);
            Some(Requirement {
                name: dep.get("name").and_then(Value::as_str)?.to_owned(),
                features: features
                    .into_iter()
                    .flatten()
                    .filter_map(|feature| feature.as_str().map(str::to_owned))
                    .collect(),
                registry_version: dep
                    .get("source")
                    .and_then(Value::as_str)
                    .filter(|source| !source.starts_with("git+"))
                    .and_then(|_| dep.get("req")?.as_str().map(str::to_owned)),
                is_dev: dep.get("kind") == Some(&Value::from("dev")),
            })
        })
        .collect()
}

/// Reads the Git source of the `pravel` dependency that a package declares.
fn git_source(package: &Value) -> Option<String> {
    let listed = package.get("dependencies").and_then(Value::as_array)?;
    let found = listed
        .iter()
        .find(|dep| dep.get("name") == Some(&Value::from("pravel")))?;
    let source = found.get("source").and_then(Value::as_str)?;
    source.strip_prefix("git+").map(str::to_owned)
}

/// Divides a Git source of Cargo, such as `https://host/pravel?branch=next`, into its URL and the reference.
fn git_origin(source: &str) -> Origin {
    let source = source.split('#').next().unwrap_or(source);
    let (url, query) = source.split_once('?').unwrap_or((source, ""));
    let reference = match query.split_once('=') {
        Some((key @ ("branch" | "tag" | "rev"), value)) => {
            vec![format!("--{key}"), value.replace("%2F", "/")]
        }
        _ => Vec::new(),
    };
    Origin::Git {
        url: url.to_owned(),
        reference,
    }
}

/// The local packages of a project and the folder of its workspace.
#[derive(Debug)]
pub struct Project {
    /// The folder of the workspace.
    pub root: PathBuf,
    /// The folder Cargo builds into.
    pub target: PathBuf,
    /// Members and dependencies by path.
    packages: Vec<Package>,
    /// The versions in which `pravel` comes from the registry.
    registry: Vec<String>,
}

impl Project {
    /// Reads the output of `cargo metadata --format-version 1`. Fails with a message when it is not that.
    pub fn parse(json: &str) -> Result<Self, String> {
        let bad = || "`cargo metadata` gave an answer that pravel cannot read".to_owned();
        let metadata: Value = serde_json::from_str(json).map_err(|_| bad())?;
        let text = |value: &Value| value.as_str().map(str::to_owned);
        let root = metadata
            .get("workspace_root")
            .and_then(text)
            .ok_or_else(bad)?;
        let members: HashSet<String> = metadata
            .get("workspace_members")
            .and_then(Value::as_array)
            .ok_or_else(bad)?
            .iter()
            .filter_map(text)
            .collect();
        let listed = metadata
            .get("packages")
            .and_then(Value::as_array)
            .ok_or_else(bad)?;
        let mut packages = Vec::new();
        for package in listed
            .iter()
            .filter(|p| p.get("source") == Some(&Value::Null))
        {
            let id = package.get("id").and_then(text).ok_or_else(bad)?;
            let name = package.get("name").and_then(text).ok_or_else(bad)?;
            let manifest = package
                .get("manifest_path")
                .and_then(text)
                .ok_or_else(bad)?;
            let dir = Path::new(&manifest).parent().map(Path::to_path_buf);
            let targets = package.get("targets").and_then(Value::as_array);
            let is_bin = |target: &&Value| {
                let kinds = target.get("kind").and_then(Value::as_array);
                kinds.is_some_and(|kinds| kinds.iter().any(|kind| kind == "bin"))
            };
            let bins = targets.into_iter().flatten().filter(is_bin);
            packages.push(Package {
                name,
                version: package
                    .get("version")
                    .and_then(text)
                    .unwrap_or_else(|| "0.1.0".to_owned()),
                dir: dir.ok_or_else(bad)?,
                bins: bins
                    .filter_map(|target| target.get("name").and_then(text))
                    .collect(),
                targets: read_targets(package),
                default_run: package.get("default_run").and_then(text),
                allowed_loops: package.pointer("/metadata/pravel/allowed-loops").cloned(),
                member: members.contains(&id),
                id,
                deps: Vec::new(),
                dependencies: declared(package),
                requirements: requirements(package),
                git: git_source(package),
            });
        }
        let local: HashSet<String> = packages.iter().map(|p| p.id.clone()).collect();
        let nodes = metadata.pointer("/resolve/nodes").and_then(Value::as_array);
        let mut edges: HashMap<String, Vec<String>> = HashMap::new();
        for node in nodes.into_iter().flatten() {
            let Some(id) = node.get("id").and_then(text) else {
                continue;
            };
            let deps = node.get("deps").and_then(Value::as_array);
            let deps = deps.into_iter().flatten();
            let deps = deps.filter_map(|dep| dep.get("pkg").and_then(text));
            edges.insert(id, deps.filter(|dep| local.contains(dep)).collect());
        }
        for package in &mut packages {
            package.deps = edges.remove(&package.id).unwrap_or_default();
        }
        let from_registry = |package: &&Value| {
            package.get("name") == Some(&Value::from("pravel"))
                && package
                    .get("source")
                    .and_then(Value::as_str)
                    .is_some_and(|s| s.starts_with("registry+"))
        };
        let registry = listed.iter().filter(from_registry);
        let target = metadata.get("target_directory").and_then(text);
        Ok(Self {
            target: target.map_or_else(|| Path::new(&root).join("target"), PathBuf::from),
            root: PathBuf::from(root),
            packages,
            registry: registry
                .filter_map(|p| p.get("version").and_then(text))
                .collect(),
        })
    }

    /// Tells where the `pravel` dependency of `package` comes from (rule CA2).
    pub fn origin(&self, package: &Package) -> Origin {
        let found = package
            .dependencies
            .iter()
            .find(|(name, _)| name == "pravel");
        if let Some(source) = &package.git {
            return git_origin(source);
        }
        match (found, self.registry.as_slice()) {
            (Some((_, Some(path))), _) => Origin::Path(path.clone()),
            (Some(_), [version]) => Origin::Version(version.clone()),
            _ => Origin::Other,
        }
    }

    /// Returns the member named `name`.
    pub fn find(&self, name: &str) -> Option<&Package> {
        self.members()
            .into_iter()
            .find(|package| package.name == name)
    }

    /// Returns the workspace members, ordered by name.
    pub fn members(&self) -> Vec<&Package> {
        let mut members: Vec<&Package> = self.packages.iter().filter(|p| p.member).collect();
        members.sort_by(|a, b| a.name.cmp(&b.name));
        members
    }

    /// Lists the packages a user can choose, for an error message: only those with a binary when `bin` is set.
    fn choices(&self, bin: bool) -> String {
        let names: Vec<&str> = self
            .members()
            .into_iter()
            .filter(|package| !bin || !package.bins.is_empty())
            .map(|package| package.name.as_str())
            .collect();
        match names.is_empty() {
            true => "none".to_owned(),
            false => names.join(", "),
        }
    }

    /// Chooses the package: `app` by name, else the one whose folder contains `cwd`. With `bin`, the package must have
    /// a binary. Fails with a message that lists the choices.
    pub fn select(&self, app: Option<&str>, cwd: &Path, bin: bool) -> Result<&Package, String> {
        let package = match app {
            Some(name) => self
                .members()
                .into_iter()
                .find(|p| p.name == name)
                .ok_or_else(|| {
                    format!(
                        "`{name}` is not a package of this workspace. Choose one of: {}",
                        self.choices(bin)
                    )
                })?,
            None => self.containing(cwd).ok_or_else(|| {
                format!(
                    "this folder is in no package. Name one: {}",
                    self.choices(bin)
                )
            })?,
        };
        match bin && package.bins.is_empty() {
            true => Err(format!("`{}` has no binary to start", package.name)),
            false => Ok(package),
        }
    }

    /// Returns the deepest member whose folder contains `cwd`.
    fn containing(&self, cwd: &Path) -> Option<&Package> {
        let real = fs::canonicalize(cwd).ok();
        let inside = |package: &&Package| {
            let dir = fs::canonicalize(&package.dir).unwrap_or_else(|_| package.dir.clone());
            cwd.starts_with(&package.dir)
                || real.as_ref().is_some_and(|real| real.starts_with(&dir))
        };
        let found = self.members().into_iter().filter(inside);
        found.max_by_key(|package| package.dir.components().count())
    }

    /// Chooses the binary `start` runs (rule CR3): `requested`, else the `default-run` of the package, else its only
    /// binary. Fails with a message that lists the binaries.
    pub fn binary(package: &Package, requested: Option<&str>) -> Result<String, String> {
        let list = package.bins.join(", ");
        match (requested, &package.default_run, package.bins.as_slice()) {
            (Some(name), _, bins) if bins.iter().any(|bin| bin == name) => Ok(name.to_owned()),
            (Some(name), ..) => Err(format!(
                "`{}` has no binary `{name}`. It has: {list}",
                package.name
            )),
            (None, Some(name), _) => Ok(name.clone()),
            (None, None, [only]) => Ok(only.clone()),
            (None, None, _) => Err(format!(
                "`{}` has several binaries: {list}. Choose one with --bin <name>",
                package.name
            )),
        }
    }

    /// Returns the folders of `package` and of every package it depends on by a path, which is what a change in the
    /// sources of the application can come from (rule CR6).
    pub fn folders(&self, package: &Package) -> Vec<PathBuf> {
        let by_id: HashMap<&str, &Package> =
            self.packages.iter().map(|p| (p.id.as_str(), p)).collect();
        let mut seen: HashSet<&str> = HashSet::from([package.id.as_str()]);
        let mut queue = vec![package];
        let mut folders = Vec::new();
        while let Some(next) = queue.pop() {
            folders.push(next.dir.clone());
            for dep in &next.deps {
                if let Some(found) = by_id.get(dep.as_str()).filter(|p| seen.insert(&p.id)) {
                    queue.push(found);
                }
            }
        }
        folders
    }
}

/// The metadata of a small workspace, for the tests of this module and of `tool`. `pravel` says where the `pravel`
/// dependency of `app` comes from: a folder, `registry`, `git+<url>`, or empty for no such dependency.
#[cfg(test)]
pub fn fixture(pravel: &str) -> String {
    use serde_json::json;
    let package = |name: &str, dir: &str, bins: &[&str], deps: Value| {
        json!({
            "name": name, "id": format!("{name} 0.1.0"), "source": null,
            "manifest_path": format!("{dir}/Cargo.toml"), "default_run": null,
            "targets": bins.iter().map(|b| json!({"name": b, "kind": ["bin"]}))
                .chain([json!({"name": name, "kind": ["lib"]})]).collect::<Vec<_>>(),
            "dependencies": deps,
        })
    };
    // `pravel` is the folder of the `pravel` dependency, `registry` for one from the registry, or empty for none.
    let dependency = match pravel {
        "" => json!([]),
        "registry" => json!([{"name": "pravel", "path": null}]),
        git if git.starts_with("git+") => json!([{"name": "pravel", "source": git}]),
        folder => json!([{"name": "pravel", "path": folder}]),
    };
    let app = package("app", "/w/app", &["app"], dependency);
    let registry = json!({"name": "pravel", "id": "pravel 0.6.0 (registry)", "version": "0.6.0",
        "source": "registry+https://github.com/rust-lang/crates.io-index", "manifest_path": "/r/pravel/Cargo.toml",
        "targets": [], "dependencies": []});
    json!({
        "workspace_root": "/w",
        "workspace_members": ["app 0.1.0", "lib 0.1.0", "tool 0.1.0", "core 0.1.0"],
        "packages": [
            app,
            package("lib", "/w/crates/lib", &[], json!([])),
            package("tool", "/w/tool", &["a", "b"], json!([])),
            package("core", "/w/crates/core", &[], json!([])),
            package("other", "/o", &[], json!([])),
            registry,
        ],
        "resolve": {"nodes": [
            {"id": "app 0.1.0", "deps": [{"pkg": "lib 0.1.0"}, {"pkg": "pravel 0.6.0 (registry)"}]},
            {"id": "lib 0.1.0", "deps": [{"pkg": "other 0.1.0"}]},
        ]},
    })
    .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A project of one application with a library, a tool with two binaries and a package without a binary.
    fn project() -> Project {
        Project::parse(&fixture("/r/crates/pravel")).unwrap()
    }

    /// CR2: `[app]` is a package of the workspace; a name that is none lists the choices.
    #[test]
    fn cr2_a_the_package_is_named() {
        let project = project();
        let cwd = Path::new("/elsewhere");
        assert_eq!(
            project.select(Some("tool"), cwd, false).unwrap().name,
            "tool"
        );
        let error = project.select(Some("nope"), cwd, false).unwrap_err();
        assert_eq!(
            error,
            "`nope` is not a package of this workspace. Choose one of: app, core, lib, tool"
        );
        let error = project.select(Some("nope"), cwd, true).unwrap_err();
        assert!(error.ends_with("Choose one of: app, tool"), "{error}");
        // `other` is a dependency by path, not a member.
        assert!(project.select(Some("other"), cwd, false).is_err());
    }

    /// CR2: without a name, the package is the one whose folder contains the current folder, also from a folder
    /// below it; a folder in no package lists the choices.
    #[test]
    fn cr2_b_the_package_of_the_folder() {
        let project = project();
        for (cwd, name) in [
            ("/w/app", "app"),
            ("/w/app/src/deep", "app"),
            ("/w/crates/lib", "lib"),
        ] {
            let found = project.select(None, Path::new(cwd), false).unwrap();
            assert_eq!(found.name, name, "{cwd}");
        }
        let error = project.select(None, Path::new("/w"), true).unwrap_err();
        assert_eq!(error, "this folder is in no package. Name one: app, tool");
    }

    /// CR3: a package without a binary cannot be started, and a binary is chosen by name, by `default-run` or as the
    /// only one.
    #[test]
    fn cr3_a_the_binary() {
        let project = project();
        let cwd = Path::new("/w");
        let error = project.select(Some("lib"), cwd, true).unwrap_err();
        assert_eq!(error, "`lib` has no binary to start");
        let app = project.select(Some("app"), cwd, true).unwrap();
        assert_eq!(Project::binary(app, None).unwrap(), "app");
        let tool = project.select(Some("tool"), cwd, true).unwrap();
        let error = Project::binary(tool, None).unwrap_err();
        assert_eq!(
            error,
            "`tool` has several binaries: a, b. Choose one with --bin <name>"
        );
        assert_eq!(Project::binary(tool, Some("b")).unwrap(), "b");
        let error = Project::binary(tool, Some("c")).unwrap_err();
        assert_eq!(error, "`tool` has no binary `c`. It has: a, b");
        let with_default = Package {
            default_run: Some("b".into()),
            ..Project::parse(&fixture("")).unwrap().packages.remove(2)
        };
        assert_eq!(Project::binary(&with_default, None).unwrap(), "b");
    }

    /// CR6: the folders to watch are those of the package and of the packages it depends on by a path, however far,
    /// and not those of registry packages or of packages it does not use.
    #[test]
    fn cr6_a_the_folders_of_the_dependencies() {
        let project = project();
        let app = project.select(Some("app"), Path::new("/w"), false).unwrap();
        let mut folders = project.folders(app);
        folders.sort();
        assert_eq!(
            folders,
            [
                Path::new("/o"),
                Path::new("/w/app"),
                Path::new("/w/crates/lib")
            ]
        );
        let tool = project
            .select(Some("tool"), Path::new("/w"), false)
            .unwrap();
        assert_eq!(project.folders(tool), [Path::new("/w/tool")]);
    }

    /// CA2: where `pravel` comes from: a folder, a version of the registry, a Git repository, or nothing known.
    #[test]
    fn ca2_a_where_pravel_comes_from() {
        let from = |pravel: &str| {
            let project = Project::parse(&fixture(pravel)).unwrap();
            let app = project.select(Some("app"), Path::new("/w"), false).unwrap();
            project.origin(app)
        };
        assert_eq!(
            from("/r/crates/pravel"),
            Origin::Path(PathBuf::from("/r/crates/pravel"))
        );
        assert_eq!(from("registry"), Origin::Version("0.6.0".to_owned()));
        assert_eq!(from(""), Origin::Other);
        let git = |reference: &[&str]| Origin::Git {
            url: "https://host/x/pravel".to_owned(),
            reference: reference.iter().map(|&word| word.to_owned()).collect(),
        };
        assert_eq!(from("git+https://host/x/pravel"), git(&[]));
        assert_eq!(
            from("git+https://host/x/pravel?branch=a%2Fb"),
            git(&["--branch", "a/b"])
        );
        assert_eq!(
            from("git+https://host/x/pravel?rev=1f#1f22"),
            git(&["--rev", "1f"])
        );
    }

    /// The requirements are what code can name: not renamed, optional, platform or build dependencies.
    #[test]
    fn requirements_are_what_code_can_name() {
        let listed = serde_json::json!({"dependencies": [
            {"name": "a", "features": ["x", "y"], "kind": null, "rename": null, "optional": false, "target": null,
             "source": "registry+x", "req": "^0.3.0"},
            {"name": "b", "features": [], "kind": "dev", "source": "git+x", "req": "^0.3.0"},
            {"name": "c", "kind": "build"},
            {"name": "d", "rename": "e"},
            {"name": "f", "optional": true},
            {"name": "g", "target": "cfg(unix)"},
        ]});
        let found = |name: &str, features: &[&str], is_dev| Requirement {
            name: name.to_owned(),
            features: features.iter().map(|&word| word.to_owned()).collect(),
            registry_version: None,
            is_dev,
        };
        let from_registry = Requirement {
            registry_version: Some("^0.3.0".to_owned()),
            ..found("a", &["x", "y"], false)
        };
        assert_eq!(
            requirements(&listed),
            [from_registry, found("b", &[], true)]
        );
    }

    /// Output that is no metadata is refused with a message.
    #[test]
    fn unreadable_metadata_is_refused() {
        assert!(Project::parse("not json").is_err());
        assert!(Project::parse("{}").is_err());
    }
}
