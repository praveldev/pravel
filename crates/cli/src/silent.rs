//! Warnings of `pravel lint` for code that compiles and then silently does not run as it reads: a method named like a
//! lifecycle hook in a block that no macro of pravel reads (design `0.11-hooks-in-class`, section 12), and a
//! `#[global]` module that no `imports` lists (rule GL7 of `0.11-global`). A doubt means no warning.

use std::{
    cell::OnceCell,
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::{Attribute, FnArg, ImplItem, ImplItemFn, Item, ItemImpl, Meta, Type, ext::IdentExt};

use crate::{
    blocks,
    project::Package,
    sources::{self, Crate},
};

/// The names of the methods of the lifecycle hooks, with the trait of each and whether it takes the signal.
const HOOKS: [(&str, &str, bool); 5] = [
    ("on_module_init", "OnModuleInit", false),
    ("on_application_bootstrap", "OnApplicationBootstrap", false),
    ("on_module_destroy", "OnModuleDestroy", false),
    (
        "before_application_shutdown",
        "BeforeApplicationShutdown",
        true,
    ),
    ("on_application_shutdown", "OnApplicationShutdown", true),
];

/// The attributes that make a struct or a block a class or a module of pravel.
const CLASSES: [&str; 6] = [
    "injectable",
    "controller",
    "gateway",
    "commands",
    "repository",
    "module",
];

/// The attributes of the language that a block may have and still be read by no macro.
const PLAIN: [&str; 7] = ["doc", "allow", "warn", "deny", "forbid", "expect", "cfg"];

/// Something that compiles and probably does not do what it reads as.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Warning {
    /// The file.
    pub file: PathBuf,
    /// The line, from 1.
    pub line: usize,
    /// The column, from 1.
    pub column: usize,
    /// The name it has, like a lint.
    pub code: &'static str,
    /// What is wrong and what to do.
    pub message: String,
}

impl Warning {
    /// Creates a warning at the start of `ident`.
    fn at(file: &Path, ident: &syn::Ident, code: &'static str, message: String) -> Self {
        let start = ident.span().start();
        Self {
            file: file.to_owned(),
            line: start.line,
            column: start.column + 1,
            code,
            message,
        }
    }

    /// Returns the warning as text, with the file relative to `root` when it lies below it.
    pub fn report(&self, root: &Path) -> String {
        let file = self.file.strip_prefix(root).unwrap_or(&self.file);
        format!(
            "warning: {}\n  --> {}:{}:{}\n",
            self.message,
            file.display(),
            self.line,
            self.column
        )
    }
}

/// Finds the warnings of the libraries and binaries of the workspace packages `members`, by place. Returns nothing when
/// a source cannot be read, because rustc will report it.
pub fn find(members: &[&Package]) -> Vec<Warning> {
    let mut crates = Vec::new();
    let mut files = HashSet::new();
    for target in members.iter().flat_map(|member| &member.targets) {
        let is_read = target
            .kinds
            .iter()
            .any(|kind| kind == "bin" || kind.ends_with("lib"));
        if !is_read {
            continue;
        }
        let is_bin = target.kinds.iter().any(|kind| kind == "bin");
        let Some(krate) = sources::read_crate(&target.root, &target.name, is_bin, &mut files)
        else {
            return Vec::new();
        };
        crates.push(krate);
    }
    // The tokens of the sources, read only when there is something to say.
    let sources = OnceCell::new();
    let sources = || sources.get_or_init(|| tokens(&crates)).as_slice();
    let mut found: Vec<Warning> = crates
        .iter()
        .flat_map(|krate| unread_hooks(krate, &sources))
        .collect();
    // Without a binary in the workspace, the root that lists the module is somewhere else.
    if members.iter().any(|member| !member.bins.is_empty()) {
        found.extend(unlisted_globals(&crates, &sources));
    }
    found.sort_by(|a, b| (&a.file, a.line, a.column).cmp(&(&b.file, b.line, b.column)));
    found.dedup();
    found
}

/// What a crate says about one class, by its name.
#[derive(Default)]
struct Class {
    /// How many structs have the name.
    structs: usize,
    /// Whether pravel knows a class or a module of the name.
    is_known: bool,
    /// Whether it is a module.
    is_module: bool,
    /// Whether it is created for each request, which has no hooks.
    is_request: bool,
    /// The hook traits that it implements.
    implemented: HashSet<&'static str>,
}

/// Returns the items of a crate that are not for tests, each with its file.
fn items(krate: &Crate) -> impl Iterator<Item = (&Path, &Item)> {
    krate
        .modules
        .iter()
        .filter(|module| !module.is_test)
        .flat_map(|module| {
            let file = module.file.as_path();
            module.items.iter().map(move |item| (file, item))
        })
}

/// Returns the last name of a path type, such as `Users` of `crate::Users<Main>`.
fn last_name(ty: &Type) -> Option<String> {
    match ty {
        Type::Path(path) => path
            .path
            .segments
            .last()
            .map(|last| last.ident.unraw().to_string()),
        _ => None,
    }
}

/// Returns the last name of the path of an attribute when it is one of `names`.
fn named<'a>(attribute: &Attribute, names: &[&'a str]) -> Option<&'a str> {
    let last = attribute.path().segments.last()?;
    names.iter().find(|name| last.ident == **name).copied()
}

/// Reads what the attributes of a struct or a block say about its class.
fn mark(class: &mut Class, attributes: &[Attribute]) {
    for attribute in attributes {
        let Some(name) = named(attribute, &CLASSES) else {
            continue;
        };
        class.is_known = true;
        class.is_module |= name == "module";
        class.is_request |= name == "injectable" && blocks::is_request_scoped(attribute);
    }
}

/// Gathers the classes of a crate.
fn classes(krate: &Crate) -> HashMap<String, Class> {
    let mut classes: HashMap<String, Class> = HashMap::new();
    for (_, item) in items(krate) {
        match item {
            Item::Struct(item) => {
                let class = classes.entry(item.ident.unraw().to_string()).or_default();
                class.structs += 1;
                mark(class, &item.attrs);
            }
            Item::Impl(block) => {
                let Some(name) = last_name(&block.self_ty) else {
                    continue;
                };
                let class = classes.entry(name).or_default();
                mark(class, &block.attrs);
                let Some((_, path, _)) = &block.trait_ else {
                    continue;
                };
                let Some(last) = path.segments.last() else {
                    continue;
                };
                if let Some((_, hook, _)) = HOOKS.iter().find(|(_, hook, _)| last.ident == hook) {
                    class.implemented.insert(hook);
                }
                let is_module = sources::declares_module(item);
                class.is_module |= is_module;
                class.is_known |=
                    is_module || last.ident == "Injectable" || last.ident == "Controller";
            }
            _ => {}
        }
    }
    classes
}

/// Tells whether no macro reads the block: it has no trait and no attribute but those of the language.
fn is_unread(block: &ItemImpl) -> bool {
    block.trait_.is_none()
        && block
            .attrs
            .iter()
            .all(|attribute| named(attribute, &PLAIN).is_some())
}

/// Tells whether a method could be the hook: `&self` or no receiver, and no parameter but the signal of a shutdown
/// hook. A method for tests only is none.
fn looks_like_hook(method: &ImplItemFn, has_signal: bool) -> bool {
    let is_test = method
        .attrs
        .iter()
        .any(|one| sources::is_test_meta(&one.meta));
    let mut signals = 0;
    let fits = method.sig.inputs.iter().all(|input| match input {
        FnArg::Receiver(receiver) => receiver.reference.is_some() && receiver.mutability.is_none(),
        FnArg::Typed(parameter) => {
            signals += 1;
            let is_signal = matches!(&*parameter.ty, ty if mentions_signal(ty));
            has_signal && signals == 1 && is_signal
        }
    });
    !is_test && fits
}

/// Tells whether a type names `ShutdownSignal`.
fn mentions_signal(ty: &Type) -> bool {
    match ty {
        Type::Path(path) => path.path.segments.iter().any(|segment| {
            segment.ident == "ShutdownSignal"
                || match &segment.arguments {
                    syn::PathArguments::AngleBracketed(list) => list.args.iter().any(|argument| {
                        matches!(argument, syn::GenericArgument::Type(ty) if mentions_signal(ty))
                    }),
                    _ => false,
                }
        }),
        _ => false,
    }
}

/// Finds the methods named like hooks in blocks that no macro reads, of classes that pravel knows.
fn unread_hooks<'a>(krate: &Crate, sources: &impl Fn() -> &'a [TokenStream]) -> Vec<Warning> {
    let classes = classes(krate);
    let mut found = Vec::new();
    for (file, item) in items(krate) {
        let Item::Impl(block) = item else {
            continue;
        };
        let Some(name) = last_name(&block.self_ty).filter(|_| is_unread(block)) else {
            continue;
        };
        let Some(class) = classes.get(&name) else {
            continue;
        };
        // With two structs of the name, it is not clear which one this block belongs to.
        if !class.is_known || class.is_request || class.structs > 1 {
            continue;
        }
        for one in &block.items {
            let ImplItem::Fn(method) = one else {
                continue;
            };
            let ident = &method.sig.ident;
            let Some((hook, _, has_signal)) = HOOKS
                .iter()
                .find(|(hook, of, _)| ident == hook && !class.implemented.contains(of))
            else {
                continue;
            };
            if !looks_like_hook(method, *has_signal) {
                continue;
            }
            // A method that the code calls does run, also from another crate such as `main.rs`.
            if sources()
                .iter()
                .any(|stream| is_called(stream.clone(), hook, *has_signal))
            {
                continue;
            }
            let attribute = if class.is_module {
                "module"
            } else {
                "injectable"
            };
            let message = format!(
                "`{name}::{hook}` never runs: pravel does not read a block without an attribute. Put \
                 `#[{attribute}]` on this block, or rename the method"
            );
            found.push(Warning::at(file, ident, "pravel::hook_never_runs", message));
        }
    }
    found
}

/// Reads the tokens of the files of the crates.
fn tokens(crates: &[Crate]) -> Vec<TokenStream> {
    let files: HashSet<&Path> = crates
        .iter()
        .flat_map(|krate| &krate.modules)
        .map(|module| module.file.as_path())
        .collect();
    files
        .into_iter()
        .filter_map(|file| fs::read_to_string(file).ok()?.parse().ok())
        .collect()
}

/// Tells whether tokens call the hook by hand: `x.name()`, `X::name`, and for a shutdown hook `x.name(signal)`. A call
/// with `&..` is that of a `ModuleBuilder`, which registers a hook of a trait.
fn is_called(stream: TokenStream, name: &str, has_signal: bool) -> bool {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    let is_punct = |at: usize, wanted: char| matches!(tokens.get(at), Some(TokenTree::Punct(found)) if found.as_char() == wanted);
    tokens.iter().enumerate().any(|(at, token)| match token {
        TokenTree::Group(group) => is_called(group.stream(), name, has_signal),
        TokenTree::Ident(word) if word == name && at > 0 => {
            if at >= 2 && is_punct(at - 1, ':') && is_punct(at - 2, ':') {
                return true;
            }
            let Some(TokenTree::Group(arguments)) = tokens.get(at + 1) else {
                return false;
            };
            let first = arguments.stream().into_iter().next();
            let fits = match first {
                None => true,
                Some(TokenTree::Punct(and)) => has_signal && and.as_char() != '&',
                Some(_) => has_signal,
            };
            is_punct(at - 1, '.') && arguments.delimiter() == Delimiter::Parenthesis && fits
        }
        _ => false,
    })
}

/// Adds every identifier of the tokens to `names`, however deep.
fn identifiers(stream: TokenStream, names: &mut HashSet<String>) {
    for token in stream {
        match token {
            TokenTree::Ident(word) => {
                names.insert(word.unraw().to_string());
            }
            TokenTree::Group(group) => identifiers(group.stream(), names),
            TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
    }
}

/// Adds what every `imports = [..]` among the tokens names, also inside `cfg_attr`.
fn listed(stream: TokenStream, names: &mut HashSet<String>) {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    for (at, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Group(group) => listed(group.stream(), names),
            TokenTree::Ident(word) if word == "imports" => {
                if let Some(TokenTree::Group(list)) = tokens.get(at + 2) {
                    identifiers(list.stream(), names);
                }
            }
            _ => {}
        }
    }
}

/// Adds every identifier of the macro calls and definitions among the tokens: what a macro imports cannot be seen.
fn in_macros(stream: TokenStream, names: &mut HashSet<String>) {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    let is_word = |at: usize| matches!(tokens.get(at), Some(TokenTree::Ident(_)));
    let is_bang = |at: usize| {
        let bang = matches!(tokens.get(at), Some(TokenTree::Punct(one)) if one.as_char() == '!');
        bang && at > 0 && is_word(at - 1)
    };
    for (at, token) in tokens.iter().enumerate() {
        let TokenTree::Group(group) = token else {
            continue;
        };
        // `name!(..)`, or `macro_rules! name { .. }`.
        let call = at > 0 && is_bang(at - 1);
        if call || (at > 1 && is_word(at - 1) && is_bang(at - 2)) {
            identifiers(group.stream(), names);
        } else {
            in_macros(group.stream(), names);
        }
    }
}

/// Finds the `#[global]` modules that no `imports` of the workspace lists: neither a list of `#[module]` nor a
/// `type Imports`, also under another name, and that no macro names.
fn unlisted_globals<'a>(
    crates: &[Crate],
    sources: &impl Fn() -> &'a [TokenStream],
) -> Vec<Warning> {
    let mut globals = Vec::new();
    let mut imported = HashSet::new();
    let mut aliases = Vec::new();
    for (file, item) in crates.iter().flat_map(items) {
        let attributes = match item {
            Item::Struct(item) => {
                let has = |name| item.attrs.iter().any(|one| named(one, &[name]).is_some());
                if has("global") && has("module") {
                    globals.push((file, &item.ident));
                }
                &item.attrs
            }
            Item::Impl(block) => {
                for one in &block.items {
                    if let ImplItem::Type(one) = one
                        && one.ident == "Imports"
                    {
                        identifiers(quote_type(&one.ty), &mut imported);
                    }
                }
                &block.attrs
            }
            Item::Type(alias) => {
                aliases.push((alias.ident.unraw().to_string(), quote_type(&alias.ty)));
                continue;
            }
            _ => continue,
        };
        for attribute in attributes {
            if let Meta::List(list) = &attribute.meta {
                listed(list.tokens.clone(), &mut imported);
            }
        }
    }
    if !globals.is_empty() {
        for stream in sources() {
            in_macros(stream.clone(), &mut imported);
        }
    }
    // An alias that is imported imports what it stands for; one alias can stand for another.
    for _ in 0..aliases.len() {
        for (alias, target) in &aliases {
            if imported.contains(alias) {
                identifiers(target.clone(), &mut imported);
            }
        }
    }
    globals
        .into_iter()
        .filter(|(_, ident)| {
            let name = ident.unraw().to_string();
            let mut renamed = crates
                .iter()
                .flat_map(|krate| &krate.modules)
                .flat_map(|module| module.tokens.renamed(&name));
            !imported.contains(&name) && !renamed.any(|other| imported.contains(other))
        })
        .map(|(file, ident)| {
            let message = format!(
                "no module imports the `#[global]` module `{ident}`: it is created only when something injects from \
                 it. List it in `imports` of the root module"
            );
            Warning::at(file, ident, "pravel::global_not_imported", message)
        })
        .collect()
}

/// Returns the tokens of a type as they are written.
fn quote_type(ty: &Type) -> TokenStream {
    use syn::spanned::Spanned;
    ty.span()
        .source_text()
        .and_then(|text| text.parse().ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;
    use crate::project::Project;

    /// An application `shop` with this library and a binary, in a folder that is removed at the end.
    struct Work(PathBuf);

    impl Work {
        /// Writes the application.
        fn new(test: &str, library: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("pravel-silent-{}-{test}", std::process::id()));
            fs::remove_dir_all(&dir).ok();
            fs::create_dir_all(dir.join("src")).unwrap();
            fs::write(dir.join("src/lib.rs"), library).unwrap();
            fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
            Self(dir)
        }

        /// Returns the messages, each after the line of its place.
        fn find(&self, has_bin: bool) -> Vec<String> {
            let mut targets = vec![
                json!({"name": "shop", "kind": ["lib"], "src_path": self.0.join("src/lib.rs")}),
            ];
            if has_bin {
                targets.push(json!({"name": "shop", "kind": ["bin"], "src_path": self.0.join("src/main.rs")}));
            }
            let metadata = json!({
                "workspace_root": self.0, "workspace_members": ["shop"],
                "packages": [{
                    "name": "shop", "id": "shop", "source": null, "manifest_path": self.0.join("Cargo.toml"),
                    "targets": targets, "dependencies": [],
                }],
            });
            let project = Project::parse(&metadata.to_string()).unwrap();
            find(&project.members())
                .into_iter()
                .map(|one| format!("{}: {}", one.line, one.message))
                .collect()
        }
    }

    impl Drop for Work {
        /// Removes the folder.
        fn drop(&mut self) {
            fs::remove_dir_all(&self.0).ok();
        }
    }

    /// A hook in a block without an attribute of a class of pravel is found, for each way to be such a class.
    #[test]
    fn a_hook_that_no_macro_reads() {
        let work = Work::new(
            "unread",
            "#[injectable]\npub struct Database;\n\
             impl Database {\n    async fn on_module_init(&self) -> Result<()> { Ok(()) }\n}\n\
             #[injectable]\nimpl Cats { fn constructor(); }\n\
             impl Cats {\n    async fn on_application_shutdown(&self, signal: Option<ShutdownSignal>) {}\n}\n\
             #[module()]\npub struct AppModule;\n\
             /// Docs.\n#[allow(dead_code)]\nimpl AppModule {\n    fn on_application_bootstrap() {}\n}\n",
        );
        let found = work.find(true);
        assert_eq!(found.len(), 3, "{found:?}");
        assert!(
            found[0].starts_with("4: `Database::on_module_init` never runs")
                && found[0].contains("`#[injectable]`"),
            "{found:?}"
        );
        assert!(
            found[1].contains("`Cats::on_application_shutdown`"),
            "{found:?}"
        );
        assert!(found[2].contains("`#[module]`"), "{found:?}");
    }

    /// What runs, what is not a hook and what is for tests is not warned about.
    #[test]
    fn what_is_no_unread_hook() {
        for (name, source) in [
            // The separate form, with and without a method of the class that it calls.
            (
                "trait",
                "#[injectable]\npub struct Database;\n\
                 impl OnModuleInit for Database {\n    async fn on_module_init(&self) -> Result<()> { Ok(()) }\n}\n\
                 impl Database {\n    async fn on_module_init(&self) -> Result<()> { Ok(()) }\n}\n",
            ),
            (
                "attribute",
                "#[injectable]\npub struct A;\n#[injectable]\nimpl A {\n    async fn on_module_init() {}\n}\n\
                 pub struct B;\n#[cfg_attr(unix, injectable)]\nimpl B {\n    fn on_module_init() {}\n}\n\
                 #[other]\nimpl A {\n    fn on_module_destroy() {}\n}\n",
            ),
            // Not a class of pravel: a type of the application with methods of its own.
            (
                "plain",
                "pub struct Hooks;\nimpl Hooks {\n    fn on_module_init(&self) {}\n}\n",
            ),
            (
                "signature",
                "#[injectable]\npub struct A;\nimpl A {\n    fn on_module_init(&mut self) {}\n    \
                 fn on_module_destroy(&self, id: i64) {}\n    fn on_application_shutdown(self) {}\n}\n",
            ),
            (
                "called",
                "#[injectable]\npub struct A;\nimpl A {\n    pub fn new() -> Self { let a = A; a.on_module_init(); a }\n    \
                 fn on_module_init(&self) {}\n}\n",
            ),
            (
                "tests",
                "#[injectable]\npub struct A;\nimpl A {\n    #[cfg(test)]\n    fn on_module_init(&self) {}\n}\n\
                 #[cfg(test)]\nimpl A {\n    fn on_module_destroy(&self) {}\n}\n\
                 #[cfg(test)]\nmod tests {\n    #[injectable]\n    pub struct B;\n    \
                 impl B {\n        fn on_module_init(&self) {}\n    }\n}\n",
            ),
        ] {
            let work = Work::new(name, source);
            assert_eq!(work.find(true), [""; 0], "{name}");
        }
    }

    /// A call by hand from another crate, here the binary, runs the method.
    #[test]
    fn a_hook_that_the_binary_calls() {
        let work = Work::new(
            "called-by-main",
            "#[injectable]\npub struct A;\nimpl A {\n    pub fn on_module_init(&self) {}\n}\n",
        );
        assert_eq!(work.find(true).len(), 1);
        let main = "fn main() {\n    shop::A.on_module_init();\n}\n";
        fs::write(work.0.join("src/main.rs"), main).unwrap();
        assert_eq!(work.find(true), [""; 0]);
    }

    /// What a macro may import is not warned about.
    #[test]
    fn gl7_what_a_macro_names() {
        let global = "#[global]\n#[module(exports = [Database])]\npub struct DatabaseModule;\n";
        for (name, root) in [
            (
                "definition",
                "macro_rules! app {\n    () => {\n        #[module(imports = [DatabaseModule])]\n        \
                 pub struct AppModule;\n    };\n}\napp!();\n",
            ),
            ("call", "application!(AppModule, DatabaseModule);\n"),
            (
                "nested",
                "fn f() {\n    with! { inner(crate::DatabaseModule) }\n}\n",
            ),
        ] {
            let work = Work::new(name, &format!("{global}{root}"));
            assert_eq!(work.find(true), [""; 0], "{name}");
        }
        let work = Work::new("other-macro", &format!("{global}app!(Other);\n"));
        assert_eq!(work.find(true).len(), 1);
    }

    /// GL7: a global module that nobody imports is found, only when the workspace has an application.
    #[test]
    fn gl7_a_global_module_that_nobody_imports() {
        let source = "#[global]\n#[module(exports = [Database])]\npub struct DatabaseModule;\n\
                      #[module(imports = [CatsModule])]\npub struct AppModule;\n";
        let work = Work::new("unlisted", source);
        let found = work.find(true);
        assert_eq!(found.len(), 1, "{found:?}");
        assert!(
            found[0].starts_with("3: no module imports the `#[global]` module `DatabaseModule`"),
            "{found:?}"
        );
        assert_eq!(work.find(false), [""; 0]);
    }

    /// An import in any form counts, and a global module of a test is none.
    #[test]
    fn gl7_what_imports_it() {
        let global =
            "#[pravel::global]\n#[module(exports = [Database])]\npub struct DatabaseModule;\n";
        for (name, root) in [
            (
                "list",
                "#[module(imports = [db::DatabaseModule])]\npub struct AppModule;\n",
            ),
            (
                "conditional",
                "#[cfg_attr(unix, module(imports = [DatabaseModule]))]\npub struct AppModule;\n",
            ),
            (
                "by-hand",
                "impl Module for AppModule {\n    type Imports = (Arc<DatabaseModule>,);\n}\n",
            ),
            (
                "renamed",
                "use crate::DatabaseModule as Db;\n#[module(imports = [Db])]\npub struct AppModule;\n",
            ),
            (
                "alias",
                "pub type Db = DatabaseModule;\n#[module(imports = [Db])]\npub struct AppModule;\n",
            ),
        ] {
            let work = Work::new(name, &format!("{global}{root}"));
            assert_eq!(work.find(true), [""; 0], "{name}");
        }
        let work = Work::new(
            "of-a-test",
            &format!("#[cfg(test)]\nmod tests {{\n{global}}}\n"),
        );
        assert_eq!(work.find(true), [""; 0]);
    }
}
