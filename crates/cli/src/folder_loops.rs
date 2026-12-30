//! Finds feature folders of a crate that use each other (rules FL-1 to FL-11).
//!
//! `#[module]` refuses modules that import each other. It cannot see a path such as `crate::profiles::fields::index(..)`,
//! so the folders can form a loop while the modules do not. This reads the paths that the sources write, without expanding
//! macros. It never says more than it knows: some uses are missed, and a package with a source that it cannot read gives
//! no warning, because rustc will report it.

use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fmt::Write as _,
    path::{Path, PathBuf},
};

use serde_json::Value;

use crate::{
    project::Package,
    sources::{self, Crate},
};

/// Feature folders of one crate that use each other.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Loop {
    /// The steps in order: each one uses the folder of the next, and the last one the first.
    steps: Vec<Step>,
}

/// One folder of a loop, with the first place where it uses the next one.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Step {
    /// The name of the folder.
    folder: String,
    /// The file of the place.
    file: PathBuf,
    /// Its line, from 1.
    line: usize,
    /// Its column, from 1: where the name of the next folder begins.
    column: usize,
}

impl Loop {
    /// Returns the places where one folder of the loop uses the next: the file, the line and the column.
    pub fn places(&self) -> impl Iterator<Item = (&Path, usize, usize)> {
        self.steps
            .iter()
            .map(|step| (step.file.as_path(), step.line, step.column))
    }

    /// Returns what is wrong and what to do.
    pub fn message(&self) -> String {
        let names: Vec<&str> = self.steps.iter().map(|step| step.folder.as_str()).collect();
        let listed: Vec<String> = names.iter().map(|name| format!("\"{name}\"")).collect();
        let listed = listed.join(", ");
        let quoted: Vec<String> = names.iter().map(|name| format!("`{name}`")).collect();
        let (how, what) = match names.len() {
            2 => ("use each other", "both need"),
            _ => ("use each other in a loop", "they share"),
        };
        let folders = match quoted.split_last() {
            Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
            None => String::new(),
        };
        format!(
            "the folders {folders} {how}. Move what {what} into a folder of its own, or allow it with `allowed-loops = [[{listed}]]` in `[package.metadata.pravel]`"
        )
    }

    /// Returns the warning, with the files relative to `root` when they lie below it.
    pub fn report(&self, root: &Path) -> String {
        let mut text = format!("warning: {}\n", self.message());
        for step in &self.steps {
            let file = step.file.strip_prefix(root).unwrap_or(&step.file);
            // Writing into a `String` does not fail.
            writeln!(
                text,
                "  --> {}:{}:{}",
                file.display(),
                step.line,
                step.column
            )
            .ok();
        }
        text
    }
}

/// Reads the value of `allowed-loops` as a list of sets of folder names. Returns `None` when it has another shape.
fn entries(value: &Value) -> Option<Vec<BTreeSet<&str>>> {
    value
        .as_array()?
        .iter()
        .map(|entry| entry.as_array()?.iter().map(Value::as_str).collect())
        .collect()
}

/// Returns the warning for an `allowed-loops` of `package` that cannot be used (rule FL-8).
pub fn unusable_allowed_loops(package: &Package) -> Option<String> {
    let value = package.allowed_loops.as_ref()?;
    entries(value).is_none().then(|| {
        format!(
            "warning: `allowed-loops` in `[package.metadata.pravel]` of `{}` is not a list of lists of folder names, so it was ignored\n",
            package.name
        )
    })
}

/// Reads each library and binary of a package as a crate. Returns `None` when a source does not read.
fn read(package: &Package) -> Option<Vec<Crate>> {
    let mut files = HashSet::new();
    let is_checked = |kind: &String| {
        matches!(
            kind.as_str(),
            "bin" | "lib" | "rlib" | "dylib" | "cdylib" | "staticlib" | "proc-macro"
        )
    };
    package
        .targets
        .iter()
        .filter(|target| target.kinds.iter().any(is_checked))
        .map(|target| {
            let name = target.name.replace('-', "_");
            let is_bin = target.kinds.iter().any(|kind| kind == "bin");
            sources::read_crate(&target.root, &name, is_bin, &mut files)
        })
        .collect()
}

/// Finds the loops among the feature folders of each library and binary of `packages`, without those that a package
/// allows. A package with a source that does not read gives none.
pub fn find(packages: &[&Package]) -> Vec<Loop> {
    let mut found = Vec::new();
    // A library and a binary that compile the same folders share their loops (rule FL-5).
    let mut told = HashSet::new();
    for package in packages {
        let Some(crates) = read(package) else {
            continue;
        };
        let allowed = package.allowed_loops.as_ref().and_then(entries);
        let allowed = allowed.unwrap_or_default();
        for krate in &crates {
            let graph = Graph::of(krate, &package.dir);
            for one in graph.loops(&allowed) {
                let folders: Vec<PathBuf> = one
                    .steps
                    .iter()
                    .filter_map(|step| graph.folders.get(&step.folder).cloned())
                    .collect();
                if told.insert(folders) {
                    found.push(one);
                }
            }
        }
    }
    found
}

/// The place of a use, ordered by the file relative to the package, then line, then column (rule FL-6).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Place {
    /// The file relative to the package.
    relative: PathBuf,
    /// The line, from 1.
    line: usize,
    /// The column, from 1.
    column: usize,
    /// The file as it was read.
    file: PathBuf,
}

/// Which folder uses which.
type Uses<'a> = BTreeMap<&'a str, BTreeSet<&'a str>>;

/// The feature folders of a crate and the uses between them.
struct Graph {
    /// The name of each feature folder, with the file of its module.
    folders: BTreeMap<String, PathBuf>,
    /// For a folder and another one that it uses, the first place where it does.
    places: BTreeMap<(String, String), Place>,
}

impl Graph {
    /// Reads the feature folders of a crate (rule FL-1) and their uses of each other (rule FL-2). Files are ordered as
    /// they lie below `package`.
    fn of(krate: &Crate, package: &Path) -> Self {
        // The module directly below the root that each module is in, or is.
        let tops: Vec<Option<usize>> = (0..krate.modules.len())
            .map(|mut at| {
                loop {
                    let parent = krate.modules.get(at)?.parent?;
                    if krate.modules.get(parent)?.parent.is_none() {
                        return Some(at);
                    }
                    at = parent;
                }
            })
            .collect();
        let mut folders = BTreeMap::new();
        for (at, top) in krate.modules.iter().enumerate() {
            let is_top = tops.get(at).copied().flatten() == Some(at);
            if !is_top || !top.is_file || top.is_test {
                continue;
            }
            let own = format!("{}_module", top.name);
            let (mut has_files, mut has_module) = (false, false);
            for (below, module) in krate.modules.iter().enumerate() {
                if module.is_test || !krate.is_below(below, at) {
                    continue;
                }
                has_files |= below != at && module.is_file;
                has_module |=
                    module.has_module || (module.parent == Some(at) && module.name == own);
            }
            if has_files && has_module {
                folders.insert(top.name.clone(), top.file.clone());
            }
        }
        let mut places: BTreeMap<(String, String), Place> = BTreeMap::new();
        for (module, top) in krate.modules.iter().zip(&tops) {
            let Some(from) = top.and_then(|at| krate.modules.get(at)) else {
                continue;
            };
            if !folders.contains_key(&from.name) {
                continue;
            }
            for path in &module.root_paths {
                if path.name == from.name || !folders.contains_key(&path.name) {
                    continue;
                }
                let relative = module.file.strip_prefix(package).unwrap_or(&module.file);
                let place = Place {
                    relative: relative.to_owned(),
                    line: path.line,
                    column: path.column,
                    file: module.file.clone(),
                };
                places
                    .entry((from.name.clone(), path.name.clone()))
                    .and_modify(|first| *first = place.clone().min(first.clone()))
                    .or_insert(place);
            }
        }
        Self { folders, places }
    }

    /// Returns the loops to report without those that `allowed` names (rules FL-7 and FL-8): first each pair of folders
    /// that use each other, then one shortest loop of each group that still reaches itself.
    fn loops(&self, allowed: &[BTreeSet<&str>]) -> Vec<Loop> {
        let mut uses: Uses = BTreeMap::new();
        for (from, to) in self.places.keys() {
            uses.entry(from).or_default().insert(to);
        }
        for entry in allowed.iter().filter(|entry| entry.len() == 2) {
            for from in entry {
                if let Some(used) = uses.get_mut(from) {
                    used.retain(|to| !entry.contains(to));
                }
            }
        }
        let pairs: Vec<[&str; 2]> = uses
            .iter()
            .flat_map(|(&from, used)| used.iter().map(move |&to| [from, to]))
            .filter(|&[from, to]| from < to && uses.get(to).is_some_and(|back| back.contains(from)))
            .collect();
        for &[one, other] in &pairs {
            remove(&mut uses, one, other);
            remove(&mut uses, other, one);
        }
        let mut found: Vec<Loop> = pairs.iter().map(|pair| self.of_folders(pair)).collect();
        // The folders of the groups that have their report.
        let mut done: BTreeSet<&str> = BTreeSet::new();
        while let Some((group, shortest)) = next_group(&uses, &done) {
            let names: BTreeSet<&str> = shortest.iter().copied().collect();
            if allowed.contains(&names) {
                for (from, to) in steps(&shortest) {
                    remove(&mut uses, from, to);
                }
            } else {
                found.push(self.of_folders(&shortest));
                done.extend(group);
            }
        }
        found
    }

    /// Returns the loop through these folders, in their order.
    fn of_folders(&self, folders: &[&str]) -> Loop {
        let steps = steps(folders)
            .filter_map(|(from, to)| {
                let place = self.places.get(&(from.to_owned(), to.to_owned()))?;
                Some(Step {
                    folder: from.to_owned(),
                    file: place.file.clone(),
                    line: place.line,
                    column: place.column,
                })
            })
            .collect();
        Loop { steps }
    }
}

/// Returns each folder of a loop with the next one, the last with the first.
fn steps<'a>(folders: &'a [&'a str]) -> impl Iterator<Item = (&'a str, &'a str)> {
    let next = folders.iter().cycle().skip(1);
    folders.iter().copied().zip(next.copied())
}

/// Leaves out that `from` uses `to`.
fn remove(uses: &mut Uses, from: &str, to: &str) {
    if let Some(used) = uses.get_mut(from) {
        used.remove(to);
    }
}

/// Returns how many steps each folder of `within` needs to reach `end`, without the folders that cannot.
fn distances<'a>(
    uses: &Uses<'a>,
    end: &'a str,
    within: impl Fn(&str) -> bool,
) -> BTreeMap<&'a str, usize> {
    let mut found = BTreeMap::from([(end, 0)]);
    let mut reached = vec![end];
    let mut distance = 0;
    while !reached.is_empty() {
        distance += 1;
        let mut next = Vec::new();
        for (&from, used) in uses {
            let is_new = within(from) && !found.contains_key(from);
            if is_new && reached.iter().any(|to| used.contains(to)) {
                next.push(from);
            }
        }
        found.extend(next.iter().map(|&from| (from, distance)));
        reached = next;
    }
    found
}

/// Returns the folders that `start` reaches, itself included.
fn reached<'a>(uses: &Uses<'a>, start: &'a str) -> BTreeSet<&'a str> {
    let mut found = BTreeSet::from([start]);
    let mut left = vec![start];
    while let Some(from) = left.pop() {
        for &to in uses.get(from).into_iter().flatten() {
            if found.insert(to) {
                left.push(to);
            }
        }
    }
    found
}

/// Returns the shortest loop of `group` that is first by its names, beginning with its first name.
fn shortest_loop<'a>(uses: &Uses<'a>, group: &BTreeSet<&'a str>) -> Option<Vec<&'a str>> {
    let mut best: Option<Vec<&str>> = None;
    for &start in group {
        // A loop through an earlier name was looked at from that name.
        let distance = distances(uses, start, |name| group.contains(name) && name > start);
        let used = |from: &str| uses.get(from).into_iter().flatten().copied();
        let Some(mut left) = used(start).filter_map(|to| distance.get(to)).min().copied() else {
            continue;
        };
        if best.as_ref().is_some_and(|best| best.len() <= left + 1) {
            continue;
        }
        let mut path = vec![start];
        let mut from = start;
        while let Some(to) = used(from).find(|to| distance.get(to) == Some(&left)) {
            if left == 0 {
                break;
            }
            path.push(to);
            from = to;
            left -= 1;
        }
        best = Some(path);
    }
    best
}

/// Returns the first group of folders that reach each other and are not in `done`, by its first name, with its
/// shortest loop.
fn next_group<'a>(
    uses: &Uses<'a>,
    done: &BTreeSet<&str>,
) -> Option<(BTreeSet<&'a str>, Vec<&'a str>)> {
    uses.keys()
        .filter(|name| !done.contains(*name))
        .find_map(|&name| {
            let back = distances(uses, name, |_| true);
            let group: BTreeSet<&str> = reached(uses, name)
                .into_iter()
                .filter(|other| back.contains_key(other))
                .collect();
            let shortest = shortest_loop(uses, &group)?;
            Some((group, shortest))
        })
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::json;

    use super::*;
    use crate::project::Project;

    /// The files of packages in a folder of the system's temporary folder, removed at the end.
    struct Work(PathBuf);

    impl Work {
        /// Writes these files below the folder of the package `app`.
        fn new(test: &str, files: &[(String, String)]) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("pravel-folder-loops-{test}-{}", std::process::id()));
            fs::remove_dir_all(&dir).ok();
            fs::create_dir_all(dir.join("app")).unwrap();
            let work = Self(dir);
            for (path, text) in files {
                work.write(path, text);
            }
            work
        }

        /// Writes a file of the package.
        fn write(&self, path: &str, text: &str) {
            let file = self.0.join("app").join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        }

        /// Reads the project: a library when there is `src/lib.rs`, a binary when there is `src/main.rs`, with
        /// `allowed` as its `allowed-loops`.
        fn project(&self, allowed: Option<Value>) -> Project {
            project_of(&self.0, &[self.0.join("app")], allowed)
        }

        /// Returns the loops, each as `a>b file:line:column, b>a file:line:column`. Fails when the sources do not
        /// read, as silence would then mean nothing.
        fn find(&self, allowed: Option<Value>) -> Vec<String> {
            let project = self.project(allowed);
            assert!(read(project.members()[0]).is_some(), "{}", self.0.display());
            described(&self.0.join("app"), &project)
        }
    }

    impl Drop for Work {
        /// Removes the folder.
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }

    /// Describes the packages in these folders as `cargo metadata` would.
    fn project_of(root: &Path, dirs: &[PathBuf], allowed: Option<Value>) -> Project {
        let mut names = Vec::new();
        let mut packages = Vec::new();
        for (at, dir) in dirs.iter().enumerate() {
            let name = format!("p{at}");
            let targets: Vec<Value> = [("lib.rs", "lib"), ("main.rs", "bin")]
                .iter()
                .map(|(file, kind)| (dir.join("src").join(file), kind))
                .filter(|(path, _)| path.is_file())
                .map(|(path, kind)| json!({"name": name, "kind": [kind], "src_path": path}))
                .collect();
            names.push(format!("{name} 0.1.0"));
            let metadata = allowed
                .as_ref()
                .map(|value| json!({"pravel": {"allowed-loops": value}}));
            packages.push(json!({
                "name": name, "id": format!("{name} 0.1.0"), "source": null,
                "manifest_path": dir.join("Cargo.toml"), "targets": targets, "dependencies": [],
                "metadata": metadata,
            }));
        }
        let metadata =
            json!({"workspace_root": root, "workspace_members": names, "packages": packages});
        Project::parse(&metadata.to_string()).unwrap()
    }

    /// Returns the loops of a project, each as `a>b file:line:column, ..`, with the files below `root`.
    fn described(root: &Path, project: &Project) -> Vec<String> {
        find(&project.members())
            .iter()
            .map(|one| {
                let names: Vec<&str> = one.steps.iter().map(|step| step.folder.as_str()).collect();
                let described: Vec<String> = one
                    .steps
                    .iter()
                    .zip(names.iter().cycle().skip(1))
                    .map(|(step, next)| {
                        let file = step.file.strip_prefix(root).unwrap();
                        let file = file.to_str().unwrap().replace('\\', "/");
                        format!(
                            "{}>{next} {file}:{}:{}",
                            step.folder, step.line, step.column
                        )
                    })
                    .collect();
                described.join(", ")
            })
            .collect()
    }

    /// Returns only the folders of each loop, as `a b`.
    fn names(found: &[String]) -> Vec<String> {
        found
            .iter()
            .map(|one| {
                let steps = one.split(", ");
                let names: Vec<&str> = steps.filter_map(|step| step.split('>').next()).collect();
                names.join(" ")
            })
            .collect()
    }

    /// Returns the files of a feature folder: `mod.rs`, a module of the usual name, and `uses.rs` with `code`.
    fn feature(name: &str, code: &str) -> Vec<(String, String)> {
        vec![
            (
                format!("src/{name}/mod.rs"),
                format!("pub mod {name}_module;\npub mod uses;\n"),
            ),
            (
                format!("src/{name}/{name}_module.rs"),
                "#[module]\npub struct M;\n".to_owned(),
            ),
            (format!("src/{name}/uses.rs"), code.to_owned()),
        ]
    }

    /// Returns a library with these features, each with the code of its `uses.rs`.
    fn library(features: &[(&str, &str)]) -> Vec<(String, String)> {
        let root: String = features
            .iter()
            .map(|(name, _)| format!("pub mod {name};\n"))
            .collect();
        let mut files = vec![("src/lib.rs".to_owned(), root)];
        for (name, code) in features {
            files.extend(feature(name, code));
        }
        files
    }

    /// Returns a `use` of each of these folders.
    fn uses(folders: &[&str]) -> String {
        folders
            .iter()
            .map(|folder| format!("use crate::{folder}::X;\n"))
            .collect()
    }

    /// Returns the loops of a library whose features use these folders.
    fn graph(test: &str, features: &[(&str, &[&str])], allowed: Option<Value>) -> Vec<String> {
        let code: Vec<(&str, String)> = features
            .iter()
            .map(|(name, used)| (*name, uses(used)))
            .collect();
        let features: Vec<(&str, &str)> = code.iter().map(|(n, c)| (*n, c.as_str())).collect();
        names(&Work::new(test, &library(&features)).find(allowed))
    }

    /// FL-1: a folder with `#[module]`, with `impl Module for` or with a `<name>_module` is a feature folder; one
    /// without a module, a single file and an inline `mod` are not.
    #[test]
    fn fl1_what_a_feature_folder_is() {
        let case = |test: &str, other: &[(&str, &str)], root: &str| {
            let mut files = library(&[("a", "use crate::b::X;\n")]);
            files[0].1.push_str(root);
            files.extend(
                other
                    .iter()
                    .map(|(p, t)| ((*p).to_owned(), (*t).to_owned())),
            );
            names(&Work::new(test, &files).find(None))
        };
        let back = "use crate::a::X;\n";
        let folder = |module: &'static str, text: &'static str| {
            [
                ("src/b/mod.rs", module),
                ("src/b/x.rs", text),
                ("src/b/uses.rs", back),
            ]
        };
        let mods = "mod x;\nmod uses;\n";
        for (test, text) in [
            ("attribute", "#[module]\nstruct B;\n"),
            ("path-attribute", "#[pravel::module()]\nstruct B;\n"),
            ("hand", "impl Module for B {\n    type Imports = ();\n}\n"),
        ] {
            let found = case(test, &folder(mods, text), "mod b;\n");
            assert_eq!(found, ["a b"], "{test}");
        }
        let alias = [
            ("src/b/mod.rs", "mod b_module;\nmod uses;\n"),
            ("src/b/b_module.rs", "pub type Database = Orm<Main>;\n"),
            ("src/b/uses.rs", back),
        ];
        assert_eq!(case("alias", &alias, "mod b;\n"), ["a b"]);
        let foreign = folder(mods, "impl candle_nn::Module for Net {}\n");
        assert!(case("foreign-trait", &foreign, "mod b;\n").is_empty());
        let none = folder(mods, "struct B;\n");
        assert!(case("no-module", &none, "mod b;\n").is_empty());
        let single = [("src/b.rs", "#[module]\nstruct B;\nuse crate::a::X;\n")];
        assert!(case("single", &single, "mod b;\n").is_empty());
        // The child of the inline `mod` has a file of its own, so only the `mod` itself has none.
        let inline = "mod b { #[module] struct B; mod c; }\n";
        assert!(case("inline", &[("src/b/c.rs", back)], inline).is_empty());
        let test_module = folder(mods, "#[cfg(test)]\n#[module]\nstruct B;\n");
        assert!(case("test-module", &test_module, "mod b;\n").is_empty());
    }

    /// FL-2: each way to write a use of another folder, with the line and the column of its name.
    #[test]
    fn fl2_what_a_use_is() {
        let cases = [
            ("use crate::b::X;", 12),
            ("fn f() { crate::b::f(); }", 17),
            ("use crate::b;", 12),
            ("use crate::b as c;", 12),
            ("use {crate::b, std};", 13),
            ("use {std, crate::b};", 18),
            ("use crate::{b::X, c};", 13),
            ("use crate::{c, b};", 16),
            ("use crate::{{b}};", 14),
            ("use super::super::b::X;", 19),
            ("use self::super::super::b::X;", 25),
            ("#[module(imports = [crate::b::BModule])] struct S;", 28),
            ("register!(crate::b::X);", 18),
        ];
        for (at, (code, column)) in cases.iter().enumerate() {
            let back = "use crate::a::X;\n";
            let files = library(&[("a", &format!("\n{code}\n")), ("b", back)]);
            let found = Work::new(&format!("form-{at}"), &files).find(None);
            let expected = format!("a>b src/a/uses.rs:2:{column}, b>a src/b/uses.rs:1:12");
            assert_eq!(found, [expected], "{code}");
        }
        // Only the first name of an entry of a group counts.
        let files = library(&[
            ("a", "use crate::c::X;\n"),
            ("b", "use crate::c::X;\n"),
            ("c", "use crate::{a::b};\n"),
        ]);
        assert_eq!(names(&Work::new("group", &files).find(None)), ["a c"]);
    }

    /// FL-2: `super` counts when it leads exactly to the root from where it is written: one for `mod.rs`, two for a
    /// file in the folder, three for an inline module in that file.
    #[test]
    fn fl2_super_leads_to_the_root() {
        let found = |test: &str, file: &str, code: &str| {
            let mut files = library(&[("a", ""), ("b", "use crate::a::X;\n")]);
            for (path, text) in &mut files {
                if path == file {
                    text.push_str(code);
                }
            }
            !Work::new(test, &files).find(None).is_empty()
        };
        let cases = [
            ("src/a/uses.rs", "use super::super::b::X;", true),
            ("src/a/uses.rs", "use super::b::X;", false),
            ("src/a/uses.rs", "use super::super::super::b::X;", false),
            ("src/a/mod.rs", "use super::b::X;", true),
            ("src/a/mod.rs", "use super::super::b::X;", false),
            (
                "src/a/uses.rs",
                "mod m { use super::super::super::b::X; }",
                true,
            ),
            ("src/a/uses.rs", "mod m { use super::super::b::X; }", false),
        ];
        for (at, (file, code, counts)) in cases.iter().enumerate() {
            assert_eq!(found(&format!("super-{at}"), file, code), *counts, "{code}");
        }
    }

    /// FL-3, FL-4: a loop that one direction would close only through an ignored form, or through code for tests,
    /// gives nothing.
    #[test]
    fn fl3_fl4_what_is_ignored() {
        let cases = [
            "// use crate::b::X;\n/* crate::b::X */\n",
            "/// Like `crate::b::X`.\nfn f() {}\n",
            "const S: &str = \"crate::b::X\";\n",
            "pub(in crate::b) fn f() {}\n",
            "fn f() { m!($crate::b::X); }\n",
            "macro_rules! m { () => { crate::b::X }; }\n",
            "fn f() { crate::b!(); crate::b(); crate::b::<u8>(); }\n",
            "fn f() { mod m { use super::super::b::X; } }\n",
            "use super::{super::b::X};\n",
            "use super::super::{b::X};\n",
            "use crate::*;\nfn f() { b::X; }\n",
            "#[cfg(test)]\nmod tests { use crate::b::X; }\n",
            "#[cfg(all(test, unix))]\nuse crate::b::X;\n",
            "#[test]\nfn f() { crate::b::f(); }\n",
            "#[tokio::test(flavor = \"multi_thread\")]\nasync fn f() { crate::b::f(); }\n",
            "impl S { #[cfg(test)] pub fn f<A, B>(a: A) -> crate::b::X { a } }\n",
            "struct S { #[cfg(test)] a: Map<u8, crate::b::X>, c: u8 }\n",
            "fn f() { #[cfg(test)] let x = if y { crate::b::f() } else { crate::b::g() }; }\n",
            "fn f() { #[cfg(test)] if a < b { crate::b::f() } else { crate::b::g() } }\n",
            "fn f() { match x { #[cfg(test)] S { a } => crate::b::f(), _ => {} } }\n",
            "fn f() { #![cfg(test)] crate::b::f(); }\n",
            "#![cfg(test)]\nuse crate::b::X;\n",
            "mod m { #![cfg(test)]\nuse crate::b::X; }\n",
            "#[module(imports = [crate::b::BModule])]\n#[cfg(test)]\nstruct T;\n",
            "#[derive(crate::b::D)]\n#[cfg(test)]\nstruct S;\n",
            "fn f() { match x { #[cfg(test)] S { a } if a > 0 => crate::b::f(), _ => {} } }\n",
            "fn f() { match x { #[cfg(test)] S { a } if a < 0 => crate::b::f(), _ => {} } }\n",
            "fn f() { #[cfg(test)] if unsafe { ready() } { crate::b::f() } }\n",
            "fn f() { #[cfg(test)] if unsafe { ready() } && on { crate::b::f() } }\n",
            "fn f() { #[cfg(test)] match unsafe { ready() } { _ => crate::b::f() } }\n",
            "fn f() { #[cfg(test)] for x in unsafe { all() } { crate::b::f() } }\n",
            "#[cfg(test)]\nimpl Marker<{ 1 }> for T { fn f() { crate::b::f() } }\n",
            "#[cfg_attr(test, derive(crate::b::Fake))]\nstruct S;\n",
            "#[cfg_attr(all(test, unix), derive(crate::b::Fake))]\nstruct S;\n",
            "fn g() { S { #[cfg(test)] cmp: |a, b| crate::b::cmp(a, b), c: 1 }; }\n",
            "fn g() { match x { #[cfg(test)] A => |a, b| crate::b::cmp(a, b), _ => {} } }\n",
            "fn g() { match x { #[cfg(test)] A => S { a: 1 } + crate::b::f(), _ => {} } }\n",
            "fn g() { #[cfg(test)] if g::<{ 1 }>() { crate::b::f() } }\n",
        ];
        let wrong: Vec<&str> = cases
            .iter()
            .enumerate()
            .filter(|(at, code)| {
                let files = library(&[("a", code), ("b", "use crate::a::X;\n")]);
                !Work::new(&format!("ignored-{at}"), &files)
                    .find(None)
                    .is_empty()
            })
            .map(|(_, code)| *code)
            .collect();
        // What follows a test counts again, and `not(test)` is no test.
        let counted = [
            "struct S { #[cfg(test)] a: Map<u8, u8>, c: crate::b::X }\n",
            "#[cfg(test)]\nfn f<A, B>() {}\nuse crate::b::X;\n",
            "#[cfg(not(test))]\nuse crate::b::X;\n",
            "#[cfg(feature = \"test\")]\nuse crate::b::X;\n",
            "#[cfg(test)]\nmod tests { fn t() {} }\nfn g() { crate::b::f() }\n",
            "#[cfg(test)]\nfn t() {}\nfn g() { crate::b::f() }\n",
            "fn g() { #[cfg(test)] if unsafe { ready() } { t() } crate::b::f() }\n",
            "fn g() { match x { #[cfg(test)] S { a } if a < 0 => t(), _ => crate::b::f() } }\n",
            "#[cfg(test)]\nimpl Marker<{ 1 }> for T {}\nuse crate::b::X;\n",
            "#[cfg_attr(test, derive(Debug))]\nstruct S { a: crate::b::X }\n",
            "#[cfg_attr(not(test), derive(crate::b::D))]\nstruct S;\n",
            "struct S(#[cfg(test)] crate::c::Y, crate::b::X);\n",
            "fn g() { match x { #[cfg(test)] crate::e::E::A => 1, _ => crate::b::f() } }\n",
            "struct S { #[cfg(test)] r#type: u8, b: crate::b::X }\n",
            "struct S { #[cfg(test)] union: u8, b: crate::b::X }\n",
            "fn g() { match x { #[cfg(test)] A => a < b, _ => crate::b::f() } }\n",
            "fn g() { match x { #[cfg(test)] A => 1 << 3, _ => crate::b::f() } }\n",
            "fn g() { #[cfg(test)] return a < b; crate::b::f(); }\n",
            "fn g() { #[cfg(test)] 'a: while i < n { t() } crate::b::f(); }\n",
            "fn g() { #[cfg(test)] { t(); } if x { crate::b::f() } }\n",
        ];
        let missed: Vec<&str> = counted
            .iter()
            .enumerate()
            .filter(|(at, code)| {
                let files = library(&[("a", code), ("b", "use crate::a::X;\n")]);
                let found = Work::new(&format!("counted-{at}"), &files).find(None);
                names(&found) != ["a b"]
            })
            .map(|(_, code)| *code)
            .collect();
        assert_eq!((wrong, missed), (Vec::<&str>::new(), Vec::<&str>::new()));
        // A file of a test module is left out as a whole, and `tests/` is not read.
        let mut files = library(&[("a", "#[cfg(test)]\nmod t;\n"), ("b", "use crate::a::X;\n")]);
        files.push((
            "src/a/uses/t.rs".to_owned(),
            "use crate::b::X;\n".to_owned(),
        ));
        files.push(("tests/t.rs".to_owned(), "use crate::b::X;\n".to_owned()));
        assert!(Work::new("test-file", &files).find(None).is_empty());
    }

    /// FL-5, FL-6: a library and a binary with the same files give one warning, and the place is the first one by
    /// path, then line.
    #[test]
    fn fl5_fl6_once_and_at_the_first_place() {
        let mut files = library(&[
            ("a", "\nuse crate::b::X;\nuse crate::b::Y;\n"),
            ("b", "use crate::a::X;\n"),
        ]);
        let root = files[0].1.clone();
        files.push(("src/main.rs".to_owned(), format!("{root}fn main() {{}}\n")));
        let work = Work::new("once", &files);
        // `z.rs` is read before `uses.rs`, which comes first by path.
        work.write(
            "src/a/mod.rs",
            "pub mod z;\npub mod uses;\npub mod a_module;\n",
        );
        work.write("src/a/z.rs", "use crate::b::Z;\n");
        work.write("src/b/mod.rs", "pub mod uses;\npub mod b_module;\n");
        let expected = "a>b src/a/uses.rs:2:12, b>a src/b/uses.rs:1:12";
        assert_eq!(work.find(None), [expected]);
        // `b_module.rs` is read after `uses.rs` and comes first by path.
        work.write(
            "src/b/b_module.rs",
            "use crate::a::X;\n#[module]\npub struct M;\n",
        );
        let expected = "a>b src/a/uses.rs:2:12, b>a src/b/b_module.rs:1:12";
        assert_eq!(work.find(None), [expected]);
    }

    /// FL-7: a loop of three gives the text for three, and the text for two is the one of the design notes.
    #[test]
    fn fl7_the_texts_of_the_report() {
        let files = library(&[
            ("a", "use crate::b::X;\n"),
            ("b", "use crate::c::X;\n"),
            ("c", "use crate::a::X;\n"),
        ]);
        let work = Work::new("three", &files);
        let project = work.project(None);
        let found = find(&project.members());
        assert_eq!(
            found[0].report(&work.0.join("app")).replace('\\', "/"),
            "warning: the folders `a`, `b` and `c` use each other in a loop. Move what they share into a folder of its own, or allow it with `allowed-loops = [[\"a\", \"b\", \"c\"]]` in `[package.metadata.pravel]`\n  --> src/a/uses.rs:1:12\n  --> src/b/uses.rs:1:12\n  --> src/c/uses.rs:1:12\n"
        );
        let files = library(&[
            ("jobs", &uses(&["profiles"])),
            ("profiles", &uses(&["jobs"])),
        ]);
        let work = Work::new("two", &files);
        let project = work.project(None);
        let found = find(&project.members());
        assert_eq!(
            found[0].report(&work.0).replace('\\', "/"),
            "warning: the folders `jobs` and `profiles` use each other. Move what both need into a folder of its own, or allow it with `allowed-loops = [[\"jobs\", \"profiles\"]]` in `[package.metadata.pravel]`\n  --> app/src/jobs/uses.rs:1:12\n  --> app/src/profiles/uses.rs:1:12\n"
        );
    }

    /// FL-7: pairs come first, then one shortest loop of each group that still reaches itself; the graph of the first
    /// real application gives its two pairs, in the same order every time.
    #[test]
    fn fl7_which_loops() {
        let two_pairs: &[(&str, &[&str])] = &[("a", &["b", "c"]), ("b", &["a"]), ("c", &["a"])];
        assert_eq!(graph("two-pairs", two_pairs, None), ["a b", "a c"]);
        // `a b c` and `a d` form one group; the shorter loop comes from the pair, the other from the rest.
        let mixed: &[(&str, &[&str])] = &[
            ("a", &["b", "d"]),
            ("b", &["c"]),
            ("c", &["a"]),
            ("d", &["a"]),
        ];
        assert_eq!(graph("mixed", mixed, None), ["a d", "a b c"]);
        // Two loops of three in one group: the first by names is told, once.
        let group: &[(&str, &[&str])] = &[
            ("a", &["b"]),
            ("b", &["d", "c"]),
            ("c", &["a"]),
            ("d", &["a"]),
        ];
        assert_eq!(graph("two-of-three", group, None), ["a b c"]);
        // The shortest loop wins over an earlier name.
        let shorter: &[(&str, &[&str])] = &[
            ("a", &["b"]),
            ("b", &["c"]),
            ("c", &["d"]),
            ("d", &["a", "e"]),
            ("e", &["f"]),
            ("f", &["d"]),
        ];
        assert_eq!(graph("shorter", shorter, None), ["d e f"]);
        let real = library(&[
            ("database", &uses(&["profiles"])),
            ("jobs", &uses(&["profiles", "settings", "database"])),
            ("profiles", &uses(&["database", "jobs", "settings"])),
            ("settings", &uses(&["database"])),
        ]);
        let work = Work::new("real", &real);
        let first = work.find(None);
        assert_eq!(names(&first), ["database profiles", "jobs profiles"]);
        for _ in 0..20 {
            assert_eq!(work.find(None), first);
        }
    }

    /// FL-8: a pair is allowed in either order, a longer loop needs all its names, another loop is still told, and a
    /// value of the wrong shape is told and allows nothing.
    #[test]
    fn fl8_allowed_loops() {
        let pair: &[(&str, &[&str])] = &[("a", &["b"]), ("b", &["a"])];
        for (at, allowed) in [json!([["a", "b"]]), json!([["b", "a"], ["x"]])]
            .into_iter()
            .enumerate()
        {
            assert!(graph(&format!("pair-{at}"), pair, Some(allowed)).is_empty());
        }
        let three: &[(&str, &[&str])] = &[("a", &["b"]), ("b", &["c"]), ("c", &["a"])];
        assert!(graph("all", three, Some(json!([["c", "a", "b"]]))).is_empty());
        assert_eq!(
            graph("part", three, Some(json!([["a", "b"]]))),
            Vec::<String>::new()
        );
        assert_eq!(
            graph("other-names", three, Some(json!([["a", "b", "x"]]))),
            ["a b c"]
        );
        let beside: &[(&str, &[&str])] = &[
            ("a", &["b", "d"]),
            ("b", &["c"]),
            ("c", &["a"]),
            ("d", &["e"]),
            ("e", &["a"]),
        ];
        let allowed = Some(json!([["a", "b", "c"]]));
        assert_eq!(graph("beside", beside, allowed.clone()), ["a d e"]);
        // A loop that shares a step with the allowed one is left out with it: the search goes on without those uses.
        let sharing: &[(&str, &[&str])] = &[
            ("a", &["b"]),
            ("b", &["c", "d"]),
            ("c", &["a"]),
            ("d", &["a"]),
        ];
        assert!(graph("sharing", sharing, allowed).is_empty());
        for (at, wrong) in [json!("jobs"), json!([["jobs", 1]]), json!(["jobs"])]
            .into_iter()
            .enumerate()
        {
            let work = Work::new(
                &format!("wrong-{at}"),
                &library(&[("a", &uses(&["b"])), ("b", &uses(&["a"]))]),
            );
            let project = work.project(Some(wrong.clone()));
            assert_eq!(
                unusable_allowed_loops(project.members()[0]).unwrap(),
                "warning: `allowed-loops` in `[package.metadata.pravel]` of `p0` is not a list of lists of folder names, so it was ignored\n",
                "{wrong}"
            );
            assert_eq!(find(&project.members()).len(), 1);
        }
    }

    /// FL-9: a file that does not parse, or one that is missing, gives no warning for its package.
    #[test]
    fn fl9_silence_in_doubt() {
        let files = library(&[("a", &uses(&["b"])), ("b", &uses(&["a"]))]);
        let work = Work::new("broken", &files);
        assert_eq!(work.find(None).len(), 1);
        let silent = || find(&work.project(None).members()).is_empty();
        work.write("src/a/a_module.rs", "impl {{\n");
        assert!(silent());
        work.write("src/a/a_module.rs", "mod missing;\n");
        assert!(silent());
    }

    /// Lists the folders below `dir` that hold a `Cargo.toml`, without `target`.
    fn package_folders(dir: &Path, found: &mut Vec<PathBuf>) {
        if dir.join("Cargo.toml").is_file() {
            found.push(dir.to_owned());
        }
        for entry in fs::read_dir(dir).unwrap().flatten() {
            if entry.file_type().unwrap().is_dir() && entry.file_name() != "target" {
                package_folders(&entry.path(), found);
            }
        }
    }

    /// FL-1 to FL-8: the examples of the repository have no loop.
    #[test]
    fn fl7_the_examples_have_no_loop() {
        let examples = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples");
        let mut dirs = Vec::new();
        package_folders(&examples, &mut dirs);
        assert!(dirs.len() >= 22, "{}", dirs.len());
        let project = project_of(&examples, &dirs, None);
        // Silence means nothing when the sources do not read.
        for package in project.members() {
            assert!(read(package).is_some(), "{}", package.dir.display());
        }
        assert_eq!(described(&examples, &project), Vec::<String>::new());
    }

    /// A new application is silent, also after the generators.
    #[test]
    fn fl2_a_generated_application_has_no_loop() {
        let work = Work::new("new", &[]);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut run = |args: &[&str], cwd: &Path| {
            let args: Vec<String> = args.iter().map(|one| (*one).to_owned()).collect();
            crate::commands::run(&args, cwd, &mut out, &mut err)
        };
        assert_eq!(run(&["new", "made"], &work.0), 0);
        let app = work.0.join("made");
        for what in ["mo", "co", "s"] {
            for name in ["cats", "dogs"] {
                assert_eq!(run(&["g", what, name], &app), 0, "{what} {name}");
            }
        }
        for args in [
            ["g", "res", "birds"].as_slice(),
            &["g", "pr", "cats-repository", "cats"],
            &["g", "gu", "roles", "cats"],
        ] {
            assert_eq!(run(args, &app), 0, "{args:?}");
        }
        let project = project_of(&work.0, &[app], None);
        assert!(read(project.members()[0]).is_some());
        assert!(find(&project.members()).is_empty());
    }
}
