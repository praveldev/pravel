//! Reads the Rust sources of a package without expanding macros: the modules of a crate, what each one declares, and the
//! names that its tokens use. This is what rule EC-L of the design notes (section 2.8) works on, and the search for
//! feature folders that use each other (rules FL-1 to FL-4).

use std::{
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
};

use proc_macro2::{Delimiter, Group, Spacing, Span, TokenStream, TokenTree};
use syn::{
    Arm, Attribute, Expr, Field, FieldValue, FnArg, ImplItem, Item, ItemMod, ItemUse, Meta, Stmt,
    TraitItem, UseTree, Variant, Visibility,
    ext::IdentExt,
    parse::{Parse, ParseStream, Parser},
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

/// Tells whether an attribute marks what it is on as compiled for tests only (rule FL-4): `test`, an attribute whose
/// last name is `test`, or a `cfg` that contains `test` outside `not(..)`.
pub fn is_test_meta(meta: &Meta) -> bool {
    let path = meta.path();
    if matches!(meta, Meta::Path(_) | Meta::List(_))
        && path
            .segments
            .last()
            .is_some_and(|last| last.ident == "test")
    {
        return true;
    }
    match meta {
        Meta::List(list) if path.is_ident("cfg") => has_test(list.tokens.clone()),
        _ => false,
    }
}

/// Tells whether the condition of a `cfg` contains `test` outside `not(..)`.
fn has_test(condition: TokenStream) -> bool {
    let mut tokens = condition.into_iter();
    while let Some(token) = tokens.next() {
        match token {
            TokenTree::Ident(word) if word == "not" => {
                tokens.next();
            }
            TokenTree::Ident(word) if word == "test" => return true,
            TokenTree::Group(group) if has_test(group.stream()) => return true,
            _ => {}
        }
    }
    false
}

/// Returns the group at `at`, when it has this delimiter.
fn group(tokens: &[TokenTree], at: usize, delimiter: Delimiter) -> Option<&Group> {
    match tokens.get(at) {
        Some(TokenTree::Group(group)) if group.delimiter() == delimiter => Some(group),
        _ => None,
    }
}

/// Tells whether the token at `at` is the punctuation `wanted`.
fn is_punct(tokens: &[TokenTree], at: usize, wanted: char) -> bool {
    matches!(tokens.get(at), Some(TokenTree::Punct(found)) if found.as_char() == wanted)
}

/// Returns the identifier at `at`, without `r#`.
fn word(tokens: &[TokenTree], at: usize) -> Option<String> {
    match tokens.get(at) {
        Some(TokenTree::Ident(word)) => Some(word.unraw().to_string()),
        _ => None,
    }
}

/// Tells whether `::` begins at `at`.
fn is_separator(tokens: &[TokenTree], at: usize) -> bool {
    matches!(tokens.get(at), Some(TokenTree::Punct(one)) if one.as_char() == ':' && one.spacing() == Spacing::Joint)
        && is_punct(tokens, at + 1, ':')
}

/// An attribute as it was found among tokens.
struct Found {
    /// Whether it is an inner one, `#![..]`.
    is_inner: bool,
    /// What is written between the brackets, `None` when that is no meta item.
    meta: Option<Meta>,
    /// Where it ends.
    end: usize,
}

impl Found {
    /// Tells whether it marks what it is on as compiled for tests only.
    fn is_test(&self) -> bool {
        self.meta.as_ref().is_some_and(is_test_meta)
    }

    /// Tells whether it is a `cfg_attr` whose attributes are there in tests only: its condition contains `test` outside
    /// `not(..)`. What it is on is compiled also without tests.
    fn adds_for_tests_only(&self) -> bool {
        let Some(Meta::List(list)) = &self.meta else {
            return false;
        };
        let is_comma =
            |token: &TokenTree| matches!(token, TokenTree::Punct(p) if p.as_char() == ',');
        let condition = list.tokens.clone().into_iter();
        list.path.is_ident("cfg_attr")
            && has_test(condition.take_while(|token| !is_comma(token)).collect())
    }
}

/// Reads the attribute that begins at `at`, `#[..]` or `#![..]`. `None` when no attribute begins there.
fn attribute(tokens: &[TokenTree], at: usize) -> Option<Found> {
    if !is_punct(tokens, at, '#') {
        return None;
    }
    let is_inner = is_punct(tokens, at + 1, '!');
    let body = at + 1 + usize::from(is_inner);
    let inside = group(tokens, body, Delimiter::Bracket)?;
    Some(Found {
        is_inner,
        meta: syn::parse2::<Meta>(inside.stream()).ok(),
        end: body + 1,
    })
}

/// Returns the attributes that follow each other from `at` on. All of them say something about the same thing.
fn attributes(tokens: &[TokenTree], at: usize) -> impl Iterator<Item = Found> {
    std::iter::successors(attribute(tokens, at), |one| attribute(tokens, one.end))
}

/// Tells whether one of the attributes in front of an item marks it as compiled for tests only.
fn is_test_item(tokens: &[TokenTree]) -> bool {
    attributes(tokens, 0).any(|one| one.is_test())
}

/// Lets `parser` read one thing from the start of `tokens`, and returns what it left. `None` when it cannot.
fn rest_after<T>(
    tokens: &[TokenTree],
    parser: impl FnOnce(ParseStream) -> syn::Result<T>,
) -> Option<Vec<TokenTree>> {
    let read = |input: ParseStream| {
        parser(input)?;
        input.parse::<TokenStream>()
    };
    let rest = read.parse2(tokens.iter().cloned().collect()).ok()?;
    Some(rest.into_iter().collect())
}

/// Returns where what the attributes at `at` are on ends: an item, a statement, an arm of a `match`, a field, a
/// parameter, a variant or an expression. `syn` reads it. Where it cannot, such as in the input of a macro, the rest of
/// the group is taken, so that code of a test is never read as code of the application.
fn skip_annotated(tokens: &[TokenTree], at: usize) -> usize {
    let start = attributes(tokens, at).last().map_or(at, |one| one.end);
    let code = tokens.get(start..).unwrap_or_default();
    // These read their own end.
    let whole = || {
        rest_after(code, Arm::parse)
            .or_else(|| rest_after(code, Stmt::parse))
            .or_else(|| rest_after(code, ImplItem::parse))
            .or_else(|| rest_after(code, TraitItem::parse))
    };
    // These are one of a list: only `,`, `;` or the end of the group may follow.
    let listed = |mut rest: Vec<TokenTree>| {
        if is_punct(&rest, 0, ',') || is_punct(&rest, 0, ';') {
            rest.remove(0);
            return Some(rest);
        }
        rest.is_empty().then_some(rest)
    };
    let one_of_a_list = || {
        rest_after(code, Field::parse_named)
            .and_then(listed)
            .or_else(|| rest_after(code, FieldValue::parse).and_then(listed))
            .or_else(|| rest_after(code, FnArg::parse).and_then(listed))
            .or_else(|| rest_after(code, Variant::parse).and_then(listed))
            .or_else(|| rest_after(code, Field::parse_unnamed).and_then(listed))
            .or_else(|| rest_after(code, Expr::parse).and_then(listed))
    };
    let rest = whole().or_else(one_of_a_list);
    tokens.len() - rest.map_or(0, |rest| rest.len())
}

/// A path that names a module below the root of the crate: `crate::name`, or as many `super` as lead to the root.
pub struct RootPath {
    /// The first name after the root.
    pub name: String,
    /// The line of that name, from 1.
    pub line: usize,
    /// The column of that name, from 1.
    pub column: usize,
}

/// Collects the paths from the root that the tokens of a module write outside tests (rules FL-2 to FL-4).
struct Paths<'a> {
    /// How many `super` lead from the module to the root.
    depth: usize,
    /// The paths found so far.
    found: &'a mut Vec<RootPath>,
}

impl Paths<'_> {
    /// Reads one level of token trees and the groups in it. `is_use` says that the level lies inside a `use`, and
    /// `is_nested` that it lies inside a `mod` which is not a module of its own here, where `super` leads elsewhere.
    fn scan(&mut self, tokens: &[TokenTree], mut is_use: bool, is_nested: bool) {
        let mut at = 0;
        while let Some(token) = tokens.get(at) {
            if attribute(tokens, at).is_some() {
                let run: Vec<Found> = attributes(tokens, at).collect();
                if run.iter().any(|one| one.is_inner && one.is_test()) {
                    return;
                }
                if run.iter().any(Found::is_test) {
                    at = skip_annotated(tokens, at);
                    continue;
                }
                for one in run {
                    // The brackets are the last token of an attribute.
                    if !one.adds_for_tests_only()
                        && let Some(inside) = group(tokens, one.end - 1, Delimiter::Bracket)
                    {
                        let inside: Vec<TokenTree> = inside.stream().into_iter().collect();
                        self.scan(&inside, is_use, is_nested);
                    }
                    at = one.end;
                }
                continue;
            }
            at += 1;
            match token {
                TokenTree::Group(group) => {
                    let inside: Vec<TokenTree> = group.stream().into_iter().collect();
                    self.scan(&inside, is_use, is_nested);
                }
                TokenTree::Punct(punct) if punct.as_char() == ';' => is_use = false,
                // `$crate` in a macro is not a path of this crate as it is written.
                TokenTree::Punct(punct) if punct.as_char() == '$' => {
                    at += usize::from(word(tokens, at).as_deref() == Some("crate"));
                }
                TokenTree::Punct(_) | TokenTree::Literal(_) => {}
                TokenTree::Ident(ident) => match ident.to_string().as_str() {
                    // `use<..>` of a returned type is not a `use`.
                    "use" => is_use = !is_punct(tokens, at, '<'),
                    "pub" => {
                        let visibility = group(tokens, at, Delimiter::Parenthesis);
                        let is_in = visibility.is_some_and(|found| {
                            let first = found.stream().into_iter().next();
                            matches!(first, Some(TokenTree::Ident(word)) if word == "in")
                        });
                        at += usize::from(is_in);
                    }
                    "macro_rules" if is_punct(tokens, at, '!') => at += 3,
                    "mod" => {
                        if let Some(body) = group(tokens, at + 1, Delimiter::Brace) {
                            let inside: Vec<TokenTree> = body.stream().into_iter().collect();
                            self.scan(&inside, false, true);
                            at += 2;
                        }
                    }
                    "crate" if is_separator(tokens, at) => {
                        self.after_root(tokens, at + 2, is_use);
                        // A group after the root was read entry by entry.
                        if group(tokens, at + 2, Delimiter::Brace).is_some() {
                            at += 3;
                        }
                    }
                    "super" => {
                        let mut count = 1;
                        let mut end = at;
                        while is_separator(tokens, end)
                            && word(tokens, end + 2).as_deref() == Some("super")
                        {
                            count += 1;
                            end += 3;
                        }
                        at = end;
                        if !is_separator(tokens, end) {
                            continue;
                        }
                        if group(tokens, end + 2, Delimiter::Brace).is_some() {
                            at = end + 3;
                        } else if count == self.depth && !is_nested {
                            self.name(tokens, end + 2, is_use);
                        }
                    }
                    _ => {}
                },
            }
        }
    }

    /// Reads what follows `crate::`, which begins at `at`: a name, or a group with a name at the start of each entry.
    fn after_root(&mut self, tokens: &[TokenTree], at: usize, is_use: bool) {
        let Some(entries) = group(tokens, at, Delimiter::Brace) else {
            self.name(tokens, at, is_use);
            return;
        };
        let inside: Vec<TokenTree> = entries.stream().into_iter().collect();
        for entry in
            inside.split(|token| matches!(token, TokenTree::Punct(p) if p.as_char() == ','))
        {
            self.after_root(entry, 0, is_use);
        }
    }

    /// Records the name at `at`, the first after the root, when it is written as a module is: before `::`, or in a
    /// `use` before `;`, `,`, `as` or the end. A macro or a function of the name is neither.
    fn name(&mut self, tokens: &[TokenTree], at: usize, is_use: bool) {
        let Some(TokenTree::Ident(ident)) = tokens.get(at) else {
            return;
        };
        let next = at + 1;
        let is_path = is_separator(tokens, next) && !is_punct(tokens, next + 2, '<');
        let is_used = is_use
            && (tokens.get(next).is_none()
                || is_punct(tokens, next, ';')
                || is_punct(tokens, next, ',')
                || word(tokens, next).as_deref() == Some("as"));
        if is_path || is_used {
            let start = ident.span().start();
            self.found.push(RootPath {
                name: ident.unraw().to_string(),
                line: start.line,
                column: start.column + 1,
            });
        }
    }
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
    /// Whether it is compiled for tests only: it or a module around it has `#[cfg(test)]`.
    pub is_test: bool,
    /// Whether it or a module around it has `#[cfg(..)]`, so that it is not in every build.
    pub is_conditional: bool,
    /// Whether it has a file of its own, so that it is not the body of an inline `mod`.
    pub is_file: bool,
    /// Whether it declares a pravel module: an item with `#[module]`, or an `impl Module for`.
    pub has_module: bool,
    /// The paths from the root that it writes outside tests.
    pub root_paths: Vec<RootPath>,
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
    /// The structs, enums, type aliases and `impl` blocks that are not for tests.
    pub items: Vec<Item>,
    /// The calls that change every route of an application, such as `set_global_prefix("api")`, with their place.
    pub settings: Vec<(String, Span)>,
    /// The `use` items that are not for tests.
    pub uses: Vec<ItemUse>,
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
    walk.file(root, None, dir, true, false, false)?;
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
        is_test: bool,
    ) -> Option<()> {
        let text = fs::read_to_string(path).ok()?;
        let stream: TokenStream = text.parse().ok()?;
        let (attributes, items) = read_items(stream).ok()?;
        self.files.insert(path.to_owned());
        let is_allowed = is_allowed || allows_dead_code(&attributes);
        let is_test = is_test || attributes.iter().any(|one| is_test_meta(&one.meta));
        let name = mod_name.map_or(self.crate_name, |(name, _)| name);
        let parent = mod_name.map(|(_, parent)| parent);
        let at = self.modules.len();
        self.module(
            name, parent, path, dir, items, is_public, is_allowed, is_test,
        )?;
        self.mark_conditional(at, &attributes);
        Some(())
    }

    /// Marks the module `at` and those below it, which were read after it, when `attributes` have a `#[cfg(..)]`.
    fn mark_conditional(&mut self, at: usize, attributes: &[Attribute]) {
        if is_conditional(attributes) {
            for module in self.modules.iter_mut().skip(at) {
                module.is_conditional = true;
            }
        }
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
        is_test: bool,
    ) -> Option<()> {
        let index = self.modules.len();
        let around = parent.and_then(|at| self.modules.get(at));
        // The body of an inline `mod` is in the file of the module around it.
        let is_file = around.is_none_or(|around| around.file != file);
        self.modules.push(Module {
            name: name.to_owned(),
            parent,
            file: file.to_owned(),
            is_public,
            is_allowed,
            is_test,
            is_conditional: false,
            is_file,
            has_module: false,
            root_paths: Vec::new(),
            declared: HashSet::new(),
            constructed: HashSet::new(),
            tokens: Tokens::default(),
            inside: HashMap::new(),
            blocks: Vec::new(),
            items: Vec::new(),
            settings: Vec::new(),
            uses: Vec::new(),
        });
        for (item, trees) in items {
            match item {
                Item::Mod(item) => self.child(index, item, trees, file, dir)?,
                other => {
                    self.item(index, &other, &trees);
                    if let Some(module) = self.modules.get_mut(index)
                        && !is_test
                        && !is_test_item(&trees)
                    {
                        settings(&trees, &mut module.settings);
                        match other {
                            Item::Use(item) => module.uses.push(item),
                            Item::Struct(_) | Item::Enum(_) | Item::Impl(_) | Item::Type(_) => {
                                module.items.push(other);
                            }
                            _ => {}
                        }
                    }
                }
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
        let is_test = module.is_test || item.attrs.iter().any(|one| is_test_meta(&one.meta));
        let inside = dir.join(&name);
        let at = self.modules.len();
        if let Some(body) = body {
            // Inner attributes are among `item.attrs`.
            let (_, items) = read_items(body.stream()).ok()?;
            self.module(
                &name,
                Some(parent),
                file,
                &inside,
                items,
                is_public,
                is_allowed,
                is_test,
            )?;
            self.mark_conditional(at, &item.attrs);
            return Some(());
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
        let mod_name = Some((name.as_str(), parent));
        self.file(&path, mod_name, &below, is_public, is_allowed, is_test)?;
        self.mark_conditional(at, &item.attrs);
        Some(())
    }

    /// Reads an item that is not a `mod` into the module `index`. `trees` are the tokens of the item.
    fn item(&mut self, index: usize, item: &Item, trees: &[TokenTree]) {
        let parents = |at: &usize| self.modules.get(*at).and_then(|found| found.parent);
        let depth = std::iter::successors(parents(&index), parents).count();
        let Some(module) = self.modules.get_mut(index) else {
            return;
        };
        if !module.is_test {
            let found = &mut module.root_paths;
            Paths { depth, found }.scan(trees, false, false);
            module.has_module |= declares_module(item) && !is_test_item(trees);
        }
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

/// Tells whether the attributes have a `#[cfg(..)]`.
pub fn is_conditional(attributes: &[Attribute]) -> bool {
    attributes.iter().any(|one| one.path().is_ident("cfg"))
}

/// The methods of an application that change every route, or what answers beside them.
const SETTINGS: [&str; 9] = [
    "set_global_prefix",
    "set_global_prefix_excluding",
    "enable_versioning",
    "enable_cors",
    "use_global_guards",
    "use_global_interceptors",
    "use_global_pipes",
    "use_global_filters",
    "connect_microservice",
];

/// Collects the calls `.name(..)` of [`SETTINGS`], however deep.
fn settings(tokens: &[TokenTree], found: &mut Vec<(String, Span)>) {
    for (at, token) in tokens.iter().enumerate() {
        let TokenTree::Group(group) = token else {
            continue;
        };
        if let Some(TokenTree::Ident(name)) = at.checked_sub(1).and_then(|at| tokens.get(at))
            && group.delimiter() == Delimiter::Parenthesis
            && at >= 2
            && is_punct(tokens, at - 2, '.')
            && SETTINGS.iter().any(|known| name == known)
        {
            let arguments = group.span().source_text().unwrap_or_default();
            found.push((format!("{name}{arguments}"), name.span()));
        }
        let inside: Vec<TokenTree> = group.stream().into_iter().collect();
        settings(&inside, found);
    }
}

/// Tells whether an item declares a pravel module: it has `#[module]`, or it is an `impl Module for`.
pub fn declares_module(item: &Item) -> bool {
    let is_attribute = |attribute: &Attribute| {
        let last = attribute.path().segments.last();
        last.is_some_and(|last| last.ident == "module")
    };
    match item {
        Item::Struct(item) => item.attrs.iter().any(is_attribute),
        Item::Impl(block) => {
            let implemented = block.trait_.as_ref();
            let last = implemented.and_then(|(_, path, _)| path.segments.last());
            // Other crates have traits of this name. Only the one of pravel has `Imports`.
            let has_imports = block
                .items
                .iter()
                .any(|item| matches!(item, ImplItem::Type(one) if one.ident == "Imports"));
            (block.trait_.is_some() && block.attrs.iter().any(is_attribute))
                || (has_imports && last.is_some_and(|last| last.ident == "Module"))
        }
        _ => false,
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
