//! Finds which type of the library a path names, as far as the sources say it without expanding macros: `crate`, `self`,
//! `super`, `use` with renames and globs, and re-exports. `migrator` of `database.rs` reads with it what the options of a
//! database name.

use proc_macro2::{TokenStream, TokenTree};
use syn::{Item, ItemUse, UseTree};

use crate::sources::Crate;

/// How many `use` items are followed before a path counts as unclear, which also ends a cycle of them.
const DEPTH: u8 = 16;

/// What a path names.
pub enum Place {
    /// The struct or enum of the library with this path from the crate root.
    Here(String),
    /// Something of another crate.
    Elsewhere,
    /// The sources do not say: a type alias, a macro, or a glob of another crate.
    Unclear,
}

/// One name that a `use` brings, or a glob.
pub struct Import {
    /// The name it binds, `None` for `*`.
    name: Option<String>,
    /// The segments it names, without the `*`. A leading `::` is an empty first segment.
    path: Vec<String>,
}

/// Adds what `item` brings to `found`.
fn flatten(item: &ItemUse, found: &mut Vec<Import>) {
    let mut prefix = match item.leading_colon {
        Some(_) => vec![String::new()],
        None => Vec::new(),
    };
    tree(&item.tree, &mut prefix, found);
}

/// Adds what a part of a `use` brings, after the segments of `prefix`.
fn tree(of: &UseTree, prefix: &mut Vec<String>, found: &mut Vec<Import>) {
    match of {
        UseTree::Path(path) => {
            prefix.push(path.ident.to_string());
            tree(&path.tree, prefix, found);
            prefix.pop();
        }
        UseTree::Name(name) => bind(
            &name.ident.to_string(),
            &name.ident.to_string(),
            prefix,
            found,
        ),
        UseTree::Rename(rename) => bind(
            &rename.ident.to_string(),
            &rename.rename.to_string(),
            prefix,
            found,
        ),
        UseTree::Glob(_) => found.push(Import {
            name: None,
            path: prefix.clone(),
        }),
        UseTree::Group(group) => {
            for one in &group.items {
                tree(one, prefix, found);
            }
        }
    }
}

/// Adds the import of `last` after `prefix` under the name `name`. `self` stands for the prefix itself.
fn bind(last: &str, name: &str, prefix: &[String], found: &mut Vec<Import>) {
    let mut path = prefix.to_vec();
    if last != "self" {
        path.push(last.to_owned());
    }
    let name = match name {
        "self" => path.last().cloned(),
        _ => Some(name.to_owned()),
    };
    if let Some(name) = name {
        found.push(Import {
            name: Some(name),
            path,
        });
    }
}

/// Adds the `use` items that are written among the tokens, however deep, such as in the body of a function.
pub fn uses_in(stream: TokenStream, found: &mut Vec<Import>) {
    let mut tokens = stream.into_iter();
    while let Some(token) = tokens.next() {
        match token {
            TokenTree::Group(group) => uses_in(group.stream(), found),
            TokenTree::Ident(word) if word == "use" => {
                let mut item = vec![TokenTree::Ident(word)];
                for next in tokens.by_ref() {
                    let is_end = matches!(&next, TokenTree::Punct(p) if p.as_char() == ';');
                    item.push(next);
                    if is_end {
                        break;
                    }
                }
                if let Ok(item) = syn::parse2::<ItemUse>(item.into_iter().collect()) {
                    flatten(&item, found);
                }
            }
            _ => {}
        }
    }
}

/// The `use` items of the module `at`.
fn imports(library: &Crate, at: usize) -> Vec<Import> {
    let mut found = Vec::new();
    for item in library
        .modules
        .get(at)
        .into_iter()
        .flat_map(|one| &one.uses)
    {
        flatten(item, &mut found);
    }
    found
}

/// The module `name` directly inside the module `at`.
fn child(library: &Crate, at: usize, name: &str) -> Option<usize> {
    library
        .modules
        .iter()
        .position(|one| one.parent == Some(at) && one.name == name)
}

/// Tells whether the module `at` declares a struct or an enum `name`.
fn declares(library: &Crate, at: usize, name: &str) -> bool {
    let module = library.modules.get(at);
    module
        .into_iter()
        .flat_map(|one| &one.items)
        .any(|item| match item {
            Item::Struct(one) => one.ident == name,
            Item::Enum(one) => one.ident == name,
            _ => false,
        })
}

/// Tells whether the first of `segments` is the library itself, by its name or after `::` by its name.
fn is_own(library: &Crate, name: &str) -> bool {
    library
        .modules
        .first()
        .is_some_and(|root| root.name == name)
}

/// What `path`, written in the module `at` where `locals` are imported too, names.
pub fn resolve(library: &Crate, at: usize, locals: &[Import], path: &[String]) -> Place {
    follow(library, at, locals, path, DEPTH)
}

/// [`resolve`] with the number of `use` items that may still be followed.
fn follow(library: &Crate, at: usize, locals: &[Import], path: &[String], depth: u8) -> Place {
    let (Some(depth), Some((first, rest))) = (depth.checked_sub(1), path.split_first()) else {
        return Place::Unclear;
    };
    match first.as_str() {
        "" => match rest.split_first() {
            Some((name, rest)) if is_own(library, name) => walk(library, 0, rest, depth),
            _ => Place::Elsewhere,
        },
        "crate" => walk(library, 0, rest, depth),
        "self" => walk(library, at, rest, depth),
        "super" => match library.modules.get(at).and_then(|one| one.parent) {
            Some(above) => follow(library, above, &[], &inside(rest), depth),
            None => Place::Unclear,
        },
        name => {
            let own = imports(library, at);
            let all = || locals.iter().chain(&own);
            if let Some(target) = bound(all(), name) {
                return match target {
                    Some(mut target) => {
                        target.extend_from_slice(rest);
                        follow(library, at, &[], &target, depth)
                    }
                    None => Place::Unclear,
                };
            }
            if child(library, at, name).is_some() || declares(library, at, name) {
                return walk(library, at, path, depth);
            }
            if is_own(library, name) {
                return walk(library, 0, rest, depth);
            }
            match through_globs(library, at, all(), path, depth) {
                Some(place) => place,
                // A bare name can come from a glob of another crate or from a macro.
                None if rest.is_empty() => Place::Unclear,
                None => Place::Elsewhere,
            }
        }
    }
}

/// `rest` of a path after `super`, written so that the module above can read it.
fn inside(rest: &[String]) -> Vec<String> {
    match rest.first().map(String::as_str) {
        Some("super") => rest.to_vec(),
        _ => std::iter::once("self".to_owned())
            .chain(rest.iter().cloned())
            .collect(),
    }
}

/// The path that one of `imports` gives the name `name`: `None` when none binds it, and `Some(None)` when several bind
/// it to different paths, as under `#[cfg]`.
fn bound<'a>(imports: impl Iterator<Item = &'a Import>, name: &str) -> Option<Option<Vec<String>>> {
    let mut found = imports
        .filter(|one| one.name.as_deref() == Some(name))
        // `use name;` of a crate says nothing new.
        .filter(|one| one.path.len() != 1 || one.path.first().is_some_and(|only| only != name));
    let first = found.next()?;
    Some(
        found
            .all(|other| other.path == first.path)
            .then(|| first.path.clone()),
    )
}

/// What `path`, whose first name is in the module `at` itself, names.
fn walk(library: &Crate, at: usize, path: &[String], depth: u8) -> Place {
    let Some((first, rest)) = path.split_first() else {
        return Place::Unclear;
    };
    if rest.is_empty() {
        if declares(library, at, first) {
            return match library.modules.get(at) {
                Some(module) => Place::Here(crate::database::path_of(
                    library,
                    module.parent,
                    &module.name,
                    first,
                )),
                None => Place::Unclear,
            };
        }
    } else if let Some(below) = child(library, at, first) {
        return walk(library, below, rest, depth);
    }
    let own = imports(library, at);
    if let Some(target) = bound(own.iter(), first) {
        return match target {
            Some(mut target) => {
                target.extend_from_slice(rest);
                follow(library, at, &[], &target, depth)
            }
            None => Place::Unclear,
        };
    }
    through_globs(library, at, own.iter(), path, depth).unwrap_or(Place::Unclear)
}

/// What `path` names when a glob of a module of the library brings its first name. `None` when none does.
fn through_globs<'a>(
    library: &Crate,
    at: usize,
    imports: impl Iterator<Item = &'a Import>,
    path: &[String],
    depth: u8,
) -> Option<Place> {
    let depth = depth.checked_sub(1)?;
    imports
        .filter(|one| one.name.is_none())
        .filter_map(|one| module_of(library, at, &one.path, depth))
        .map(|module| walk(library, module, path, depth))
        .find(|place| !matches!(place, Place::Unclear))
}

/// The module of the library that `path`, written in the module `at`, names.
fn module_of(library: &Crate, at: usize, path: &[String], depth: u8) -> Option<usize> {
    let depth = depth.checked_sub(1)?;
    let (first, rest) = path.split_first()?;
    let (start, rest) = match first.as_str() {
        "crate" => (0, rest),
        "self" => (at, rest),
        "super" => (library.modules.get(at)?.parent?, rest),
        "" => match rest.split_first() {
            Some((name, rest)) if is_own(library, name) => (0, rest),
            _ => return None,
        },
        name if child(library, at, name).is_some() => (at, path),
        name if is_own(library, name) => (0, rest),
        name => {
            let mut target = bound(imports(library, at).iter(), name)??;
            target.extend_from_slice(rest);
            return module_of(library, at, &target, depth);
        }
    };
    rest.iter()
        .try_fold(start, |module, name| match name.as_str() {
            "super" => library.modules.get(module)?.parent,
            _ => child(library, module, name).or_else(|| {
                let mut target = bound(imports(library, module).iter(), name)??;
                // The target of a `use` is read where the `use` is written.
                if target.first().is_some_and(|first| first == name) {
                    target.insert(0, "self".to_owned());
                }
                module_of(library, module, &target, depth)
            }),
        })
}
