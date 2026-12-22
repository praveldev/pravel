//! Reads the Rust sources of a package without expanding macros: the modules of a crate, what each one declares, and the
//! names that its tokens use. This is what rule EC-L of the design notes (section 2.8) works on.

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::{
    Attribute, Item, ItemMod, Meta, UseTree, Visibility,
    ext::IdentExt,
    parse::{ParseStream, Parser},
    spanned::Spanned,
};

use crate::blocks;

/// The names that some tokens use: every identifier with how often it is written, the paths `a::b` and `a::*` (also in
/// a nested `use`). Doc comments and strings have no identifiers, so they never count.
#[derive(Default)]
pub struct Tokens {
    /// How often each identifier is written.
    counts: HashMap<String, usize>,
    /// The pairs `(a, b)` of `a::b`, and `(a, "*")` of `a::*`. A group after `a::` pairs `a` with everything in it.
    pairs: HashSet<(String, String)>,
    /// The pairs `(a, b)` of `a as b`, which is how a module is given another name.
    renames: HashSet<(String, String)>,
}

impl Tokens {
    /// Adds the names of a run of token trees, groups included.
    pub fn add(&mut self, tokens: &[TokenTree]) {
        for (at, token) in tokens.iter().enumerate() {
            match token {
                TokenTree::Ident(word) => {
                    let word = word.unraw().to_string();
                    *self.counts.entry(word.clone()).or_default() += 1;
                    self.add_path(&word, tokens.get(at + 1..).unwrap_or_default());
                }
                TokenTree::Group(group) => {
                    let inside: Vec<TokenTree> = group.stream().into_iter().collect();
                    self.add(&inside);
                }
                TokenTree::Punct(_) | TokenTree::Literal(_) => {}
            }
        }
    }

    /// Adds the names of a stream of tokens.
    pub fn add_stream(&mut self, stream: TokenStream) {
        let tokens: Vec<TokenTree> = stream.into_iter().collect();
        self.add(&tokens);
    }

    /// Adds what follows the identifier `word`, which is `rest`: `::name`, `::*`, `::{..}` or `as name`.
    fn add_path(&mut self, word: &str, rest: &[TokenTree]) {
        match rest {
            [TokenTree::Punct(one), TokenTree::Punct(two), next, ..]
                if one.as_char() == ':' && two.as_char() == ':' =>
            {
                match next {
                    TokenTree::Ident(name) => {
                        self.pairs
                            .insert((word.to_owned(), name.unraw().to_string()));
                    }
                    TokenTree::Punct(star) if star.as_char() == '*' => {
                        self.pairs.insert((word.to_owned(), "*".to_owned()));
                    }
                    TokenTree::Group(group) if group.delimiter() == Delimiter::Brace => {
                        let mut inside = Vec::new();
                        leaves(group.stream(), &mut inside);
                        self.pairs
                            .extend(inside.into_iter().map(|name| (word.to_owned(), name)));
                    }
                    _ => {}
                }
            }
            [TokenTree::Ident(keyword), TokenTree::Ident(alias), ..] if keyword == "as" => {
                self.renames
                    .insert((word.to_owned(), alias.unraw().to_string()));
            }
            _ => {}
        }
    }

    /// Returns the names that `name` is given with `as`.
    pub fn renamed<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a str> {
        let is_name = move |(from, _): &&(String, String)| from == name;
        self.renames
            .iter()
            .filter(is_name)
            .map(|(_, to)| to.as_str())
    }

    /// Returns how often the identifier `name` is written.
    pub fn count(&self, name: &str) -> usize {
        self.counts.get(name).copied().unwrap_or(0)
    }

    /// Tells whether `qualifier::name` or `qualifier::*` is written, also inside a nested `use`.
    pub fn has_path(&self, qualifier: &str, name: &str) -> bool {
        let has = |name: &str| {
            self.pairs
                .contains(&(qualifier.to_owned(), name.to_owned()))
        };
        has(name) || has("*")
    }
}

/// Collects every identifier and every `*` inside a group, however deep.
fn leaves(stream: TokenStream, found: &mut Vec<String>) {
    for token in stream {
        match token {
            TokenTree::Ident(word) => found.push(word.unraw().to_string()),
            TokenTree::Punct(star) if star.as_char() == '*' => found.push("*".to_owned()),
            TokenTree::Group(group) => leaves(group.stream(), found),
            TokenTree::Punct(_) | TokenTree::Literal(_) => {}
        }
    }
}

/// Tells whether tokens contain an identifier that is one of `names`.
pub fn mentions(stream: TokenStream, names: &[&str]) -> bool {
    stream.into_iter().any(|token| match token {
        TokenTree::Ident(word) => names.iter().any(|name| word == name),
        TokenTree::Group(group) => mentions(group.stream(), names),
        TokenTree::Punct(_) | TokenTree::Literal(_) => false,
    })
}

/// Tells whether attributes silence the lint `dead_code`: `allow` or `expect` of it or of `unused`, also inside
/// `cfg_attr`.
pub fn allows_dead_code(attributes: &[Attribute]) -> bool {
    attributes.iter().any(|attribute| {
        let path = attribute.path();
        let is_lint =
            path.is_ident("allow") || path.is_ident("expect") || path.is_ident("cfg_attr");
        match &attribute.meta {
            Meta::List(list) => is_lint && mentions(list.tokens.clone(), &["dead_code", "unused"]),
            _ => false,
        }
    })
}

/// An item with the token trees that it was read from.
type Read = (Item, Vec<TokenTree>);

/// Reads the items of a token stream, and with each the token trees that it was read from.
fn read_items(stream: TokenStream) -> syn::Result<(Vec<Attribute>, Vec<Read>)> {
    let read = |input: ParseStream| {
        let attributes = input.call(Attribute::parse_inner)?;
        let mut items = Vec::new();
        while !input.is_empty() {
            let mut cursor = input.cursor();
            let item: Item = input.parse()?;
            let end = input.cursor();
            let mut trees = Vec::new();
            while cursor != end {
                let Some((tree, next)) = cursor.token_tree() else {
                    break;
                };
                trees.push(tree);
                cursor = next;
            }
            items.push((item, trees));
        }
        Ok((attributes, items))
    };
    read.parse2(stream)
}

/// A block that declares a class by itself: the place of the class name in it.
pub struct Block {
    /// The name of the class.
    pub class: String,
    /// The line of the name, from 1.
    pub line: usize,
    /// The column of the name, from 1.
    pub column: usize,
    /// Whether the block itself silences `dead_code`.
    pub is_allowed: bool,
}

/// A module of a crate, as far as its own tokens go: the body of an inline `mod` is a module of its own.
pub struct Module {
    /// The name in the `mod` item, or the name of the crate for its root.
    pub name: String,
    /// The index of the module around it, `None` for the root.
    pub parent: Option<usize>,
    /// The file it is written in.
    pub file: PathBuf,
    /// Whether every `mod` from the root to it is `pub`, so that other crates can reach it.
    pub is_public: bool,
    /// Whether it or a module around it silences `dead_code`.
    pub is_allowed: bool,
    /// The names it declares itself (`struct`, `enum`, `union`, `type`, `trait`, `mod`) or imports (`use`, also `as`).
    pub declared: HashSet<String>,
    /// The classes that one of its blocks declares with `constructor`: the block writes their `struct`.
    pub constructed: HashSet<String>,
    /// The names its own tokens use.
    pub tokens: Tokens,
    /// For a class, how often its name is written inside the blocks of that class in this module. These do not name it.
    pub inside: HashMap<String, usize>,
    /// The blocks for which the macro writes an empty class.
    pub blocks: Vec<Block>,
}

/// A crate of a package: a library or a binary, with its modules. The first module is the root.
pub struct Crate {
    /// Whether it is a binary.
    pub is_bin: bool,
    /// Its modules.
    pub modules: Vec<Module>,
}

impl Crate {
    /// Tells whether `module` is `ancestor` or lies below it.
    pub fn is_below(&self, module: usize, ancestor: usize) -> bool {
        let mut next = Some(module);
        while let Some(index) = next {
            if index == ancestor {
                return true;
            }
            next = self.modules.get(index).and_then(|found| found.parent);
        }
        false
    }

    /// Tells whether any of its modules writes the identifier `name`.
    pub fn writes(&self, name: &str) -> bool {
        self.modules
            .iter()
            .any(|module| module.tokens.count(name) > 0)
    }
}

/// Reads a crate from its root file, following the `mod` declarations. The files that were read are added to `files`.
/// Returns `None` when a file is missing, cannot be read or does not parse: rustc will say so, and nothing here is
/// said without the whole picture.
pub fn read_crate(
    root: &Path,
    name: &str,
    is_bin: bool,
    files: &mut HashSet<PathBuf>,
) -> Option<Crate> {
    let mut walk = Walk {
        modules: Vec::new(),
        files,
        crate_name: name,
    };
    let dir = root.parent()?;
    walk.file(root, None, dir, true, false)?;
    Some(Crate {
        is_bin,
        modules: walk.modules,
    })
}

/// The state of reading a crate.
struct Walk<'a> {
    /// The modules found so far.
    modules: Vec<Module>,
    /// The files read.
    files: &'a mut HashSet<PathBuf>,
    /// The name of the crate, which is the name of its root module.
    crate_name: &'a str,
}

impl Walk<'_> {
    /// Reads a file as a module: `name` and `parent` say which, `dir` is where the files of its `mod` items are. The
    /// root has no parent. Returns `None` when the file does not parse, or one of its `mod` files fails.
    fn file(
        &mut self,
        path: &Path,
        mod_name: Option<(&str, usize)>,
        dir: &Path,
        is_public: bool,
        is_allowed: bool,
    ) -> Option<()> {
        let text = fs::read_to_string(path).ok()?;
        let stream: TokenStream = text.parse().ok()?;
        let (attributes, items) = read_items(stream).ok()?;
        self.files.insert(path.to_owned());
        let is_allowed = is_allowed || allows_dead_code(&attributes);
        let name = mod_name.map_or(self.crate_name, |(name, _)| name);
        let parent = mod_name.map(|(_, parent)| parent);
        self.module(name, parent, path, dir, items, is_public, is_allowed)
    }

    /// Adds the module with these items and the modules inside it.
    #[allow(clippy::too_many_arguments)]
    fn module(
        &mut self,
        name: &str,
        parent: Option<usize>,
        file: &Path,
        dir: &Path,
        items: Vec<Read>,
        is_public: bool,
        is_allowed: bool,
    ) -> Option<()> {
        let index = self.modules.len();
        self.modules.push(Module {
            name: name.to_owned(),
            parent,
            file: file.to_owned(),
            is_public,
            is_allowed,
            declared: HashSet::new(),
            constructed: HashSet::new(),
            tokens: Tokens::default(),
            inside: HashMap::new(),
            blocks: Vec::new(),
        });
        for (item, trees) in items {
            match item {
                Item::Mod(item) => self.child(index, item, trees, file, dir)?,
                other => self.item(index, &other, &trees),
            }
        }
        Some(())
    }

    /// Reads a `mod` item of the module `parent`, which is in `file`, with its files in `dir`. `trees` are the tokens of
    /// the item.
    fn child(
        &mut self,
        parent: usize,
        item: ItemMod,
        mut trees: Vec<TokenTree>,
        file: &Path,
        dir: &Path,
    ) -> Option<()> {
        let name = item.ident.unraw().to_string();
        let body = match item.content {
            Some(_) => match trees.pop()? {
                TokenTree::Group(body) if body.delimiter() == Delimiter::Brace => Some(body),
                _ => return None,
            },
            None => None,
        };
        let module = self.modules.get_mut(parent)?;
        module.declared.insert(name.clone());
        // What is left of an inline `mod` is its head: the attributes, the name and the visibility.
        module.tokens.add(&trees);
        let is_public = module.is_public && matches!(item.vis, Visibility::Public(_));
        let is_allowed = module.is_allowed || allows_dead_code(&item.attrs);
        let inside = dir.join(&name);
        if let Some(body) = body {
            // Inner attributes are among `item.attrs`.
            let (_, items) = read_items(body.stream()).ok()?;
            return self.module(
                &name,
                Some(parent),
                file,
                &inside,
                items,
                is_public,
                is_allowed,
            );
        }
        let (path, below) = match explicit_path(&item.attrs) {
            Some(relative) => {
                let path = file.parent()?.join(relative);
                let below = match path.file_name().is_some_and(|name| name == "mod.rs") {
                    true => path.parent()?.to_owned(),
                    false => path.with_extension(""),
                };
                (path, below)
            }
            None => {
                let plain = dir.join(format!("{name}.rs"));
                let path = match plain.is_file() {
                    true => plain,
                    false => inside.join("mod.rs"),
                };
                (path, inside)
            }
        };
        self.file(&path, Some((&name, parent)), &below, is_public, is_allowed)
    }

    /// Reads an item that is not a `mod` into the module `index`. `trees` are the tokens of the item.
    fn item(&mut self, index: usize, item: &Item, trees: &[TokenTree]) {
        let Some(module) = self.modules.get_mut(index) else {
            return;
        };
        match item {
            Item::Struct(item) => declare(module, &item.ident),
            Item::Enum(item) => declare(module, &item.ident),
            Item::Union(item) => declare(module, &item.ident),
            Item::Type(item) => declare(module, &item.ident),
            Item::Trait(item) => declare(module, &item.ident),
            Item::Use(item) => imported(&item.tree, &mut module.declared),
            Item::Impl(block) => {
                if let Some(class) = blocks::class(block) {
                    let class = class.unraw().to_string();
                    let mut own = Tokens::default();
                    own.add(trees);
                    *module.inside.entry(class.clone()).or_default() += own.count(&class);
                    if blocks::has_function(block, "constructor") {
                        module.constructed.insert(class.clone());
                    }
                    if blocks::declares_class(block, trees) {
                        let start = block.self_ty.span().start();
                        module.blocks.push(Block {
                            class,
                            line: start.line,
                            column: start.column + 1,
                            is_allowed: allows_dead_code(&block.attrs),
                        });
                    }
                }
            }
            _ => {}
        }
        module.tokens.add(trees);
    }
}

/// Records that a module declares the name `ident`.
fn declare(module: &mut Module, ident: &syn::Ident) {
    module.declared.insert(ident.unraw().to_string());
}

/// Records the names that a `use` tree binds: the last name of a path, or what it is renamed to.
fn imported(tree: &UseTree, names: &mut HashSet<String>) {
    match tree {
        UseTree::Path(path) => imported(&path.tree, names),
        UseTree::Name(name) => {
            names.insert(name.ident.unraw().to_string());
        }
        UseTree::Rename(rename) => {
            names.insert(rename.rename.unraw().to_string());
        }
        UseTree::Glob(_) => {}
        UseTree::Group(group) => {
            for tree in &group.items {
                imported(tree, names);
            }
        }
    }
}

/// Returns the file of a `#[path = "file.rs"] mod x;`.
fn explicit_path(attributes: &[Attribute]) -> Option<String> {
    attributes.iter().find_map(|attribute| {
        let value = attribute.meta.require_name_value().ok()?;
        if !attribute.path().is_ident("path") {
            return None;
        }
        match &value.value {
            syn::Expr::Lit(syn::ExprLit {
                lit: syn::Lit::Str(text),
                ..
            }) => Some(text.value()),
            _ => None,
        }
    })
}

/// Lists the files with the extension `rs` below a package folder: every folder except `target`, those whose name starts
/// with `.`, and those that hold a package of their own.
pub fn rust_files(package: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut folders = vec![package.to_owned()];
    while let Some(folder) = folders.pop() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            if kind.is_dir() {
                let hidden = name.starts_with('.') || name == "target";
                if !hidden && !path.join("Cargo.toml").is_file() {
                    folders.push(path);
                }
            } else if path.extension().is_some_and(|extension| extension == "rs") {
                found.push(path);
            }
        }
    }
    found
}
