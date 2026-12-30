//! Finds a block that declares an empty class which nothing names (rule EC-L of the design notes, section
//! 2.8).
//!
//! `#[injectable]`, `#[controller]` and `#[gateway]` on an `impl` block without `constructor` and `new`
//! declare an empty class when none of that name is in scope. A mistake in the name of the class, or a missing `use`,
//! makes a new class silently, and its routes or methods are missing. rustc reports the class that nothing names, but not
//! in a `pub` module of a library, which is how `pravel new` lays out a project. This reads the sources of the workspace
//! and finds those blocks. It never says more than it knows: a doubt counts as a name, and a source it cannot read ends
//! the search without a word, because rustc will report it.

use std::{
    collections::HashSet,
    fs,
    path::{Path, PathBuf},
};

use proc_macro2::TokenStream;

use crate::{
    project::Package,
    sources::{self, Crate, Tokens},
};

/// A block whose class nothing names.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Finding {
    /// The file of the block.
    pub file: PathBuf,
    /// The line of the name of the class in the block, from 1.
    pub line: usize,
    /// The column of the name of the class in the block, from 1.
    pub column: usize,
    /// The name of the class.
    pub class: String,
}

impl Finding {
    /// Returns what is wrong and what to do.
    pub fn message(&self) -> String {
        format!(
            "nothing names the class `{}`, which this block declares. Check the name and the `use` of the class, or list it in a module",
            self.class
        )
    }

    /// Returns the report of the finding as `level` (`warning` or `error`): the text, then the place as rustc writes it,
    /// with the file relative to `root` when it lies below it.
    pub fn report(&self, root: &Path, level: &str) -> String {
        let file = self.file.strip_prefix(root).unwrap_or(&self.file);
        format!(
            "{level}: {}\n  --> {}:{}:{}\n",
            self.message(),
            file.display(),
            self.line,
            self.column
        )
    }

    /// Returns what tells this finding from another one when lines move: the file and the class.
    pub fn key(&self) -> (PathBuf, String) {
        (self.file.clone(), self.class.clone())
    }
}

/// A crate that was read, and whether its package has a binary.
struct Read {
    /// The crate.
    krate: Crate,
    /// Whether the package of the crate has a binary, which is where a library of the package is used.
    has_bin: bool,
}

/// A block that declares a class, in a module of a crate that was read.
struct Candidate<'a> {
    /// The index of the crate.
    krate: usize,
    /// The index of the module in the crate.
    module: usize,
    /// The name of the class.
    class: &'a str,
    /// The place of the name.
    finding: Finding,
}

/// Finds the blocks of the packages `checked` whose class nothing names. `all` are the packages of the workspace: their
/// code counts as a place that names a class. Returns nothing when a source cannot be read, and the findings by place.
pub fn find(checked: &[&Package], all: &[&Package]) -> Vec<Finding> {
    let Some((reads, files)) = read_packages(checked) else {
        return Vec::new();
    };
    let mut pending = candidates(&reads);
    pending.retain(|candidate| !is_named(candidate, &reads, &Tokens::default()));
    if !pending.is_empty() {
        let Some(elsewhere) = read_elsewhere(all, &files) else {
            return Vec::new();
        };
        pending.retain(|candidate| !is_named(candidate, &reads, &elsewhere));
    }
    let mut found: Vec<Finding> = pending.into_iter().map(|one| one.finding).collect();
    found.sort();
    found.dedup();
    found
}

/// Reads the libraries and binaries of the packages. Returns the crates and the files that they are made of, or `None`
/// when a source does not read.
fn read_packages(packages: &[&Package]) -> Option<(Vec<Read>, HashSet<PathBuf>)> {
    let mut files = HashSet::new();
    let mut reads = Vec::new();
    for package in packages {
        for target in &package.targets {
            let is_bin = target.kinds.iter().any(|kind| kind == "bin");
            let is_lib = target.kinds.iter().any(|kind| {
                matches!(
                    kind.as_str(),
                    "lib" | "rlib" | "dylib" | "cdylib" | "staticlib" | "proc-macro"
                )
            });
            if !is_bin && !is_lib {
                continue;
            }
            let name = target.name.replace('-', "_");
            let krate = sources::read_crate(&target.root, &name, is_bin, &mut files)?;
            reads.push(Read {
                krate,
                has_bin: !package.bins.is_empty(),
            });
        }
    }
    Some((reads, files))
}

/// Lists the blocks that declare a class which no `struct`, `enum`, `union`, `type`, `trait` or `use` of its module
/// declares, and that nothing silences (rules EC-L1 and EC-L4).
fn candidates(reads: &[Read]) -> Vec<Candidate<'_>> {
    let mut found = Vec::new();
    for (krate, read) in reads.iter().enumerate() {
        for (module, one) in read.krate.modules.iter().enumerate() {
            // The users of a library without a binary are elsewhere, if its module can be reached from outside.
            let is_elsewhere = !read.krate.is_bin && !read.has_bin && one.is_public;
            if one.is_allowed || is_elsewhere {
                continue;
            }
            for block in &one.blocks {
                let is_declared =
                    one.declared.contains(&block.class) || one.constructed.contains(&block.class);
                if is_declared || block.is_allowed {
                    continue;
                }
                found.push(Candidate {
                    krate,
                    module,
                    class: &block.class,
                    finding: Finding {
                        file: one.file.clone(),
                        line: block.line,
                        column: block.column,
                        class: block.class.clone(),
                    },
                });
            }
        }
    }
    found
}

/// Tells whether something names the class of a candidate (rules EC-L2 and EC-L3): its own module outside the blocks of
/// the class, a module below it with `super::`, a path through its module, or any other crate or file, which may use the
/// name as it is.
fn is_named(candidate: &Candidate, reads: &[Read], elsewhere: &Tokens) -> bool {
    let Some(krate) = reads.get(candidate.krate).map(|read| &read.krate) else {
        return true;
    };
    let Some(module) = krate.modules.get(candidate.module) else {
        return true;
    };
    let class = candidate.class;
    let inside = module.inside.get(class).copied().unwrap_or(0);
    if module.tokens.count(class) > inside {
        return true;
    }
    let is_below = |at: usize| at != candidate.module && krate.is_below(at, candidate.module);
    let uses_super = krate
        .modules
        .iter()
        .enumerate()
        .any(|(at, below)| is_below(at) && below.tokens.has_path("super", class));
    if uses_super {
        return true;
    }
    let all = reads
        .iter()
        .flat_map(|read| read.krate.modules.iter().map(|module| &module.tokens))
        .chain([elsewhere]);
    for tokens in all {
        // The root is also `crate`, and a `use` may give the module another name.
        let mut names = vec![module.name.as_str()];
        if module.parent.is_none() {
            names.push("crate");
        }
        names.extend(tokens.renamed(&module.name));
        if names.iter().any(|name| tokens.has_path(name, class)) {
            return true;
        }
    }
    let in_other_crate = reads
        .iter()
        .enumerate()
        .any(|(at, read)| at != candidate.krate && read.krate.writes(class));
    in_other_crate || elsewhere.count(class) > 0
}

/// Reads the tokens of every file of the packages that is not among the `read` files: tests, examples, benchmarks, build
/// scripts, other packages. Returns `None` when a file does not lex.
fn read_elsewhere(packages: &[&Package], read: &HashSet<PathBuf>) -> Option<Tokens> {
    let mut tokens = Tokens::default();
    for package in packages {
        for path in sources::rust_files(&package.dir) {
            if read.contains(&path) {
                continue;
            }
            let text = fs::read_to_string(&path).ok()?;
            let stream: TokenStream = text.parse().ok()?;
            tokens.add_stream(stream);
        }
    }
    Some(tokens)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::project::Project;

    /// A set of files in a folder of the system's temporary folder, removed at the end.
    struct Work(PathBuf);

    impl Work {
        /// Writes the packages: each has a name and its files below its own folder.
        fn new(test: &str, packages: &[(&str, Vec<(&str, &str)>)]) -> Self {
            let dir = std::env::temp_dir()
                .join(format!("pravel-empty-class-{test}-{}", std::process::id()));
            fs::remove_dir_all(&dir).ok();
            fs::create_dir_all(&dir).unwrap();
            for (name, files) in packages {
                for (path, text) in files {
                    let file = dir.join(name).join(path);
                    fs::create_dir_all(file.parent().unwrap()).unwrap();
                    fs::write(file, text).unwrap();
                }
            }
            Self(dir)
        }

        /// Returns the findings for all packages, or only for `only`, as `file:line:column class` below the folder.
        fn find(&self, only: Option<&str>) -> Vec<String> {
            find_in(&self.0, only)
        }
    }

    impl Drop for Work {
        /// Removes the folder.
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }

    /// Describes the packages that are the folders of `root` as `cargo metadata` would: a library when a package has
    /// `src/lib.rs` and a binary when it has `src/main.rs`. Returns the findings for all of them, or only for `only`, as
    /// `file:line:column class` below `root`.
    fn find_in(root: &Path, only: Option<&str>) -> Vec<String> {
        let mut packages = Vec::new();
        let mut names = Vec::new();
        for entry in fs::read_dir(root).unwrap().flatten() {
            let dir = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let mut targets = Vec::new();
            for (file, kind) in [("lib.rs", "lib"), ("main.rs", "bin")] {
                let path = dir.join("src").join(file);
                if path.is_file() {
                    targets.push(json!({"name": name, "kind": [kind], "src_path": path}));
                }
            }
            names.push(format!("{name} 0.1.0"));
            packages.push(json!({
                "name": name, "id": format!("{name} 0.1.0"), "source": null,
                "manifest_path": dir.join("Cargo.toml"), "targets": targets, "dependencies": [],
            }));
        }
        let metadata =
            json!({"workspace_root": root, "workspace_members": names, "packages": packages});
        let project = Project::parse(&metadata.to_string()).unwrap();
        let members = project.members();
        let checked: Vec<&Package> = members
            .iter()
            .copied()
            .filter(|member| only.is_none_or(|name| member.name == name))
            .collect();
        find(&checked, &members)
            .iter()
            .map(|found| {
                let file = found.file.strip_prefix(root).unwrap();
                let file = file.to_str().unwrap().replace('\\', "/");
                format!("{file}:{}:{} {}", found.line, found.column, found.class)
            })
            .collect()
    }

    /// `#[commands]` declares a class as `#[controller]` does, and a mistake in its name is found.
    #[test]
    fn a_commands_block_that_nothing_names() {
        let block = "use pravel_app::commands;\n\n#[commands(\"a\")]\nimpl UserzCommands {\n    #[command(\"b\")]\n    pub fn b() {}\n}\n";
        let work = Work::new(
            "commands",
            &[("app", app_with(&[("src/users_service.rs", block)]))],
        );
        assert_eq!(
            work.find(None),
            ["app/src/users_service.rs:4:6 UserzCommands"]
        );
    }

    /// The files of an application: a library with `pub mod`, as `pravel new` lays it out, and a `main.rs`.
    const APP: [(&str, &str); 4] = [
        (
            "src/lib.rs",
            "pub mod users_controller;\npub mod users_service;\n",
        ),
        ("src/main.rs", "fn main() {}\n"),
        ("src/users_controller.rs", ""),
        ("src/users_service.rs", ""),
    ];

    /// Returns the files of `APP`, without those that `more` replaces, and `more`.
    fn app_with<'a>(more: &[(&'a str, &'a str)]) -> Vec<(&'a str, &'a str)> {
        let kept = APP
            .iter()
            .filter(|one| more.iter().all(|new| new.0 != one.0));
        kept.chain(more).copied().collect()
    }

    /// Runs `find` on one application with these files added, and returns what it reports.
    fn on_app(test: &str, more: &[(&str, &str)]) -> Vec<String> {
        Work::new(test, &[("app", app_with(more))]).find(None)
    }

    /// The text of a service whose class is `UsersService`.
    const SERVICE: &str = "#[injectable]\nimpl UsersService {\n    pub fn all(&self) {}\n}\n";

    /// A mistyped controller or service is reported at its name; the right name is silent.
    #[test]
    fn a_mistyped_class_is_reported() {
        let controller = "use pravel::prelude::*;\n\n#[controller(\"users\")]\nimpl UserzController {\n    #[get]\n    pub fn list() -> String {\n        String::new()\n    }\n}\n";
        let service = "use pravel::prelude::*;\n\n#[injectable]\nimpl UserzService {\n    pub fn all(&self) {}\n}\n";
        let module = "use crate::{users_controller::UsersController, users_service::UsersService};\n\n#[module(controllers = [UsersController], providers = [UsersService])]\npub struct UsersModule;\n";
        let found = on_app(
            "typo",
            &[
                ("src/users_controller.rs", controller),
                ("src/users_service.rs", service),
                ("src/users_module.rs", module),
            ],
        );
        assert_eq!(
            found,
            [
                "app/src/users_controller.rs:4:6 UserzController",
                "app/src/users_service.rs:4:6 UserzService"
            ]
        );
        let (controller, service) = (
            controller.replace("Userz", "Users"),
            service.replace("Userz", "Users"),
        );
        let found = on_app(
            "typo-right",
            &[
                ("src/users_controller.rs", &controller),
                ("src/users_service.rs", &service),
                ("src/users_module.rs", module),
            ],
        );
        assert_eq!(found, Vec::<String>::new());
    }

    /// A block without the `use` of its class is reported, and is silent with it.
    #[test]
    fn a_missing_use_is_reported() {
        let cats = "pub mod cats_service;\n\n#[derive(Default)]\npub struct CatsService {}\n";
        let block = "use pravel::prelude::*;\n\n#[injectable]\nimpl CatsService {\n    pub fn all(&self) {}\n}\n";
        let fixed = "use pravel::prelude::*;\nuse super::CatsService;\n\n#[injectable]\nimpl CatsService {\n    pub fn all(&self) {}\n}\n";
        let files = |block| {
            vec![
                ("src/lib.rs", "pub mod cats;\n"),
                ("src/main.rs", "fn main() {}\n"),
                ("src/cats/mod.rs", cats),
                ("src/cats/cats_service.rs", block),
            ]
        };
        let work = Work::new("use", &[("app", files(block))]);
        assert_eq!(
            work.find(None),
            ["app/src/cats/cats_service.rs:4:6 CatsService"]
        );
        let work = Work::new("use-fixed", &[("app", files(fixed))]);
        assert_eq!(work.find(None), Vec::<String>::new());
    }

    /// A class named only in a test, in `main.rs`, in a macro call, or by a path through its module is silent.
    #[test]
    fn a_name_elsewhere_is_silent() {
        let service = ("src/users_service.rs", SERVICE);
        assert_eq!(on_app("alone", &[service]).len(), 1);
        let with_macro = "register!(UsersService);\n#[injectable]\nimpl UsersService {\n    pub fn all(&self) {}\n}\n";
        let cases = [
            (
                "test",
                ("tests/app.rs", "use app::users_service::UsersService;\n"),
            ),
            (
                "main",
                ("src/main.rs", "fn main() { let _ = UsersService; }\n"),
            ),
            ("macro-here", ("src/users_service.rs", with_macro)),
            (
                "macro-path",
                (
                    "src/lib.rs",
                    "pub mod users_controller;\npub mod users_service;\nregister!(users_service::UsersService);\n",
                ),
            ),
            (
                "renamed",
                (
                    "src/lib.rs",
                    "pub mod users_controller;\npub mod users_service;\nuse users_service as svc;\nfn f() { svc::UsersService; }\n",
                ),
            ),
            (
                "glob",
                (
                    "src/users_controller.rs",
                    "pub use crate::users_service::*;\n",
                ),
            ),
        ];
        for (test, file) in cases {
            assert_eq!(
                on_app(test, &[service, file]),
                Vec::<String>::new(),
                "{test}"
            );
        }
    }

    /// A class with hooks only, with `fn constructor();`, or with `#[allow(dead_code)]` is silent; so is one whose
    /// method reads a field, one with `new`, and a request-scoped one.
    #[test]
    fn a_class_that_is_declared_elsewhere_is_silent() {
        let blocks = [
            "#[injectable]\nimpl OnModuleInit for UsersService {\n    async fn on_module_init(&self) {}\n}\n",
            "#[injectable]\nimpl UsersService {\n    fn constructor();\n}\n",
            "#[injectable]\nimpl UsersService {\n    fn constructor(a: A);\n}\n#[injectable]\nimpl UsersService {\n    pub fn all(&self) {}\n}\n",
            "#[allow(dead_code)]\n#[injectable]\nimpl UsersService {\n    pub fn all(&self) {}\n}\n",
            "#![allow(dead_code)]\n#[injectable]\nimpl UsersService {\n    pub fn all(&self) {}\n}\n",
            "#[injectable]\nimpl UsersService {\n    pub fn all(&self) -> u8 {\n        self.count\n    }\n}\n",
            "#[injectable]\nimpl UsersService {\n    pub fn new() -> Self {\n        Self {}\n    }\n}\n",
            "#[injectable(scope = REQUEST)]\nimpl UsersService {\n    pub fn new() -> Self {\n        Self {}\n    }\n}\n",
            "struct UsersService;\n#[injectable]\nimpl UsersService {\n    pub fn all(&self) {}\n}\n",
        ];
        for (at, block) in blocks.iter().enumerate() {
            let file = ("src/users_service.rs", *block);
            assert_eq!(
                on_app(&format!("declared-{at}"), &[file]),
                Vec::<String>::new(),
                "{block}"
            );
        }
        let lib = "#[allow(dead_code)]\npub mod users_controller;\npub mod users_service;\n";
        let controller = "#[controller(\"\")]\nimpl UsersController {}\n";
        let found = on_app(
            "allowed-module",
            &[
                ("src/lib.rs", lib),
                ("src/users_service.rs", SERVICE),
                ("src/users_controller.rs", controller),
            ],
        );
        assert_eq!(found, ["app/src/users_service.rs:2:6 UsersService"]);
    }

    /// An inline `mod` is a module of its own: the name in the module around it does not name the class.
    #[test]
    fn an_inline_module_is_a_module_of_its_own() {
        let main = "mod users {\n    #[injectable]\n    impl UsersService {\n        pub fn all(&self) {}\n    }\n}\n\nfn main() {\n    let _ = UsersService;\n}\n";
        let work = Work::new("inline", &[("app", vec![("src/main.rs", main)])]);
        assert_eq!(work.find(None), ["app/src/main.rs:3:10 UsersService"]);
        let child = "mod users {\n    #[injectable]\n    impl UsersService {\n        pub fn all(&self) {}\n    }\n    mod tests {\n        use super::*;\n    }\n}\nfn main() {}\n";
        let work = Work::new("inline-super", &[("app", vec![("src/main.rs", child)])]);
        assert_eq!(work.find(None), Vec::<String>::new());
    }

    /// Another package of the workspace names a class, and a library without a binary is left to its users.
    #[test]
    fn a_workspace_with_two_packages() {
        let block = "#[injectable]\nimpl HiddenService {\n    pub fn all(&self) {}\n}\n";
        let shared = vec![
            ("src/lib.rs", "mod hidden;\npub mod open;\n"),
            ("src/hidden.rs", block),
            ("src/open.rs", "#[injectable]\nimpl OpenService {}\n"),
        ];
        let named = vec![("src/main.rs", "fn main() { let _ = HiddenService; }\n")];
        let work = Work::new("two", &[("shared", shared.clone()), ("app", named)]);
        // `OpenService` is reachable through `pub`, so its users are elsewhere.
        assert_eq!(work.find(None), Vec::<String>::new());
        let silent = vec![("src/main.rs", "fn main() {}\n")];
        let work = Work::new("two-loud", &[("shared", shared), ("app", silent)]);
        assert_eq!(work.find(None), ["shared/src/hidden.rs:2:6 HiddenService"]);
        // Only the packages asked for are reported.
        assert_eq!(work.find(Some("app")), Vec::<String>::new());
    }

    /// A source that does not parse ends the search without a word.
    #[test]
    fn a_source_that_does_not_parse_is_left_to_rustc() {
        let broken = ("src/users_controller.rs", "impl {{\n");
        let found = on_app("broken", &[broken, ("src/users_service.rs", SERVICE)]);
        assert_eq!(found, Vec::<String>::new());
    }

    /// A gateway and a trait block are found like a service.
    #[test]
    fn a_gateway_and_a_trait_block_are_found() {
        let gateway = "#[gateway]\nimpl EventsGateway {\n    #[subscribe_message(\"x\")]\n    pub fn on_x() {}\n}\n";
        let guard =
            "#[injectable]\nimpl CanActivate for AuthGuard {\n    fn can_activate(&self) {}\n}\n";
        let found = on_app(
            "kinds",
            &[
                ("src/users_controller.rs", gateway),
                ("src/users_service.rs", guard),
            ],
        );
        assert_eq!(
            found,
            [
                "app/src/users_controller.rs:2:6 EventsGateway",
                "app/src/users_service.rs:2:22 AuthGuard"
            ]
        );
    }

    /// A new application with a module, a controller and a service made by `generate` is silent.
    #[test]
    fn a_generated_application_is_silent() {
        let work = Work::new("new", &[]);
        let (mut out, mut err) = (Vec::new(), Vec::new());
        let mut run = |args: &[&str], cwd: &Path| {
            let args: Vec<String> = args.iter().map(|one| (*one).to_owned()).collect();
            crate::commands::run(&args, cwd, &mut out, &mut err)
        };
        assert_eq!(run(&["new", "app"], &work.0), 0);
        for what in ["mo", "co", "s"] {
            assert_eq!(run(&["g", what, "cats"], &work.0.join("app")), 0, "{what}");
        }
        assert_eq!(work.find(None), Vec::<String>::new());
    }

    /// The example of the repository, the program of the README, is silent.
    #[test]
    fn the_example_is_silent() {
        let example = Path::new(env!("CARGO_MANIFEST_DIR")).join("../pravel/examples/hello.rs");
        let text = fs::read_to_string(example).unwrap();
        let work = Work::new("example", &[("app", vec![("src/main.rs", text.as_str())])]);
        assert_eq!(work.find(None), Vec::<String>::new());
    }
}
