//! What the sources and the manifest of a package say about its databases: the markers, the `Migrator`, the packages
//! that a command needs, and where a new migration goes. `generate resource` and the commands for the database read it.

use std::{
    path::{Component, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::{ImplItem, Item, ItemImpl, Type, Visibility, spanned::Spanned};

use crate::{
    commands::{Step, refuse_unusual_mod},
    project::Requirement,
    resolve::{Import, Place, resolve, uses_in},
    sources::{Crate, is_conditional, mentions},
};

/// The drivers of `pravel-orm`.
pub const DRIVERS: [&str; 3] = ["sqlite", "postgres", "mysql"];

/// A package that a command needs, with its features.
pub struct Need {
    /// The name of the package.
    pub package: &'static str,
    /// The features it must have.
    pub features: Vec<&'static str>,
    /// Whether only the test needs it.
    pub is_dev: bool,
}

/// Refuses when the manifest lacks a package or a feature of `needed`, with the commands that add what is missing (rule
/// GR5). `what` is what needs them, such as `the fields need`.
pub fn check_packages(present: &[Requirement], needed: &[Need], what: &str) -> Result<(), String> {
    let mut lines = Vec::new();
    for (is_dev, command) in [(false, "pravel add"), (true, "pravel add -D")] {
        let mut packages = Vec::new();
        let mut features = Vec::new();
        for need in needed.iter().filter(|need| need.is_dev == is_dev) {
            // A test can use what the application has.
            let found: Vec<&Requirement> = present
                .iter()
                .filter(|one| one.name == need.package && (is_dev || !one.is_dev))
                .collect();
            let on = |wanted: &str| {
                let implied: &[&str] = match (need.package, wanted) {
                    ("tokio", "macros") => &["macros", "full"],
                    ("tokio", "rt") => &["rt", "rt-multi-thread", "full"],
                    _ => &[],
                };
                found
                    .iter()
                    .flat_map(|one| &one.features)
                    .any(|have| have == wanted || implied.contains(&have.as_str()))
            };
            let missing: Vec<String> = need
                .features
                .iter()
                .filter(|wanted| !on(wanted))
                .map(|feature| format!("{}/{feature}", need.package))
                .collect();
            if found.is_empty() || !missing.is_empty() {
                packages.push(need.package);
                features.extend(missing);
            }
        }
        if !packages.is_empty() {
            let features = match features.is_empty() {
                true => String::new(),
                false => format!(" -F {}", features.join(",")),
            };
            lines.push(format!("  {command} {}{features}", packages.join(" ")));
        }
    }
    if lines.is_empty() {
        return Ok(());
    }
    Err(format!(
        "{what} packages that this project does not have. Nothing was changed. Run this, then the same command \
         again:\n{}",
        lines.join("\n")
    ))
}

/// A type of the library that a trait is implemented for.
pub struct Implemented<'a> {
    /// The name of the type.
    pub name: String,
    /// Its path, `crate::database::MainDb`.
    pub path: String,
    /// Whether it and every `mod` above it are `pub`.
    pub is_public: bool,
    /// Whether a `#[cfg(..)]` can leave it out of a build.
    pub is_conditional: bool,
    /// The file of the first `impl` block.
    pub file: &'a Path,
    /// The index of the module of the first `impl` block.
    pub module: usize,
    /// The `impl` blocks: several are alternatives under `#[cfg]`.
    pub blocks: Vec<&'a ItemImpl>,
}

/// An `impl` whose type is no plain struct or enum of the library.
pub struct Unknown<'a> {
    /// The type as it is named.
    name: String,
    /// The file of the block.
    file: &'a Path,
    /// The block.
    block: &'a ItemImpl,
}

/// The types of the library with an `impl` of the trait `name`, in the order of their paths, and the blocks whose type
/// is not found.
pub fn implementations<'a>(
    library: &'a Crate,
    name: &str,
) -> (Vec<Implemented<'a>>, Vec<Unknown<'a>>) {
    let mut found: Vec<Implemented> = Vec::new();
    let mut unknown = Vec::new();
    for (index, module) in library.modules.iter().enumerate() {
        for item in &module.items {
            let Item::Impl(block) = item else { continue };
            let is_of_trait = block.trait_.as_ref().is_some_and(|(_, path, _)| {
                path.segments.last().is_some_and(|last| last.ident == name)
            });
            if !is_of_trait {
                continue;
            }
            let last = match &*block.self_ty {
                Type::Path(of) => of.path.segments.last(),
                _ => None,
            };
            let plain = last.filter(|last| last.arguments.is_none());
            // The type is beside the block, or in the only other place that declares the name.
            let declared = |at: usize, wanted: &syn::Ident| {
                let items = &library.modules.get(at)?.items;
                items.iter().find_map(|item| {
                    let (ident, visibility, attributes) = match item {
                        Item::Struct(one) => (&one.ident, &one.vis, &one.attrs),
                        Item::Enum(one) => (&one.ident, &one.vis, &one.attrs),
                        _ => return None,
                    };
                    let is_pub = matches!(visibility, Visibility::Public(_));
                    (ident == wanted).then(|| (at, is_pub, is_conditional(attributes)))
                })
            };
            let place = plain.and_then(|last| {
                let beside = declared(index, &last.ident);
                let (at, is_pub, is_under_cfg) = beside.or_else(|| {
                    (0..library.modules.len()).find_map(|at| declared(at, &last.ident))
                })?;
                let home = library.modules.get(at)?;
                let is_under_cfg = is_under_cfg || home.is_conditional;
                Some((home, is_pub, is_under_cfg, last.ident.to_string()))
            });
            let Some((home, is_pub, is_under_cfg, type_name)) = place else {
                unknown.push(Unknown {
                    name: last.map_or_else(|| "..".to_owned(), |last| last.ident.to_string()),
                    file: &module.file,
                    block,
                });
                continue;
            };
            let path = path_of(library, home.parent, &home.name, &type_name);
            match found.iter_mut().find(|one| one.path == path) {
                // Several blocks are alternatives, so that one of them is always there.
                Some(one) => {
                    one.is_conditional = is_under_cfg;
                    one.blocks.push(block);
                }
                None => found.push(Implemented {
                    name: type_name,
                    path,
                    is_public: is_pub && home.is_public,
                    is_conditional: is_under_cfg
                        || module.is_conditional
                        || is_conditional(&block.attrs),
                    file: &module.file,
                    module: index,
                    blocks: vec![block],
                }),
            }
        }
    }
    found.sort_by(|a, b| a.path.cmp(&b.path));
    (found, unknown)
}

/// Refuses an `impl` of the trait `of` whose type pravel cannot name: a second database or migrator would be written
/// beside it.
fn refuse_unknown(unknown: &[Unknown], cwd: &Path, of: &str) -> Result<(), String> {
    let Some(one) = unknown.first() else {
        return Ok(());
    };
    let file = slashed(one.file.strip_prefix(cwd).unwrap_or(one.file));
    Err(format!(
        "`{file}` has `impl {of} for {}`, but pravel finds no plain struct or enum of that name in the library. \
         Nothing was changed. Declare it there as a `pub struct` without generics, or write the files by hand",
        one.name
    ))
}

/// The path from the crate root to `item` in the module `name`, whose parent is `parent`.
pub fn path_of(library: &Crate, mut parent: Option<usize>, name: &str, item: &str) -> String {
    let mut names = vec![item];
    let mut name = name;
    while let Some(above) = parent.and_then(|at| library.modules.get(at)) {
        names.push(name);
        (name, parent) = (&above.name, above.parent);
    }
    names.push("crate");
    names.reverse();
    names.join("::")
}

/// Tells whether an `impl ModuleOptions` is that of a database: its `Options` are `OrmOptions`.
fn is_options(block: &ItemImpl) -> bool {
    block.items.iter().any(|item| {
        matches!(item, ImplItem::Type(one) if one.ident == "Options" && matches!(&one.ty, Type::Path(path)
            if path.path.segments.last().is_some_and(|last| last.ident == "OrmOptions")))
    })
}

/// The structs of the library that are markers of a database, in the order of their paths. Fails when `wanted` names none
/// of them and there is an `impl ModuleOptions` with `OrmOptions` whose type is not found.
pub fn databases<'a>(
    library: &'a Crate,
    dir: &Path,
    wanted: Option<&str>,
) -> Result<Vec<Implemented<'a>>, String> {
    let (mut markers, mut unknown) = implementations(library, "ModuleOptions");
    markers.retain(|one| one.blocks.iter().any(|block| is_options(block)));
    unknown.retain(|one| is_options(one.block));
    // A database that the user named and that is known settles the choice.
    if !markers.iter().any(|one| is_named(one, wanted)) {
        refuse_unknown(&unknown, dir, "ModuleOptions")?;
    }
    Ok(markers)
}

/// Tells whether `wanted` is the name or the path of `one`.
pub fn is_named(one: &Implemented, wanted: Option<&str>) -> bool {
    wanted.is_some_and(|wanted| one.name == wanted || one.path == wanted)
}

/// The names of the databases, for a message: the path in place of a name that two of them have.
pub fn listed(markers: &[Implemented]) -> String {
    let names: Vec<&str> = markers
        .iter()
        .map(|one| {
            let same = markers.iter().filter(|other| other.name == one.name);
            match same.count() {
                1 => one.name.as_str(),
                _ => one.path.as_str(),
            }
        })
        .collect();
    names.join(", ")
}

/// Says that there are several databases and `--database` has to choose one.
pub fn several(markers: &[Implemented]) -> String {
    let listed = listed(markers);
    let first = listed.split(", ").next().unwrap_or_default();
    format!(
        "the project has several databases: {listed}. Nothing was changed. Choose one with --database {first}"
    )
}

impl Marker {
    /// Reads which migrator the options of `one` name.
    pub fn of(one: &Implemented) -> Self {
        let mut calls = Vec::new();
        let mut imports = Vec::new();
        for block in &one.blocks {
            if let Some(stream) = tokens_of(*block) {
                uses_in(stream.clone(), &mut imports);
                migrator_calls(stream, &mut calls);
            }
        }
        let runs_function = one.blocks.iter().any(|block| {
            tokens_of(*block).is_some_and(|stream| mentions(stream, &["migrations_run"]))
        });
        Self {
            runs_function,
            path: one.path.clone(),
            name: one.name.clone(),
            at_start: calls.iter().any(|(at_start, _)| *at_start),
            runs: calls.pop().map(|(_, path)| path),
            module: one.module,
            imports,
        }
    }
}

/// The marker of the database that the files use.
pub struct Marker {
    /// Its path.
    pub path: String,
    /// Its name.
    pub name: String,
    /// The segments of the type that its options name last in `.migrations::<..>()` or `.migrator::<..>()`.
    pub runs: Option<Vec<String>>,
    /// The module in which they are written.
    module: usize,
    /// What the `impl` blocks import themselves.
    imports: Vec<Import>,
    /// Whether they run it at the start.
    pub at_start: bool,
    /// Whether they give a function of their own to run at the start, with `migrations_run`.
    pub runs_function: bool,
}

/// The call that makes the options of a database name the `Migrator` of this path: `migrations` runs it at the start,
/// and `migrator` does not, which keeps the function of `migrations_run`.
pub fn migrator_call(migrator: &str, runs_function: bool) -> String {
    let method = match runs_function {
        true => "migrator",
        false => "migrations",
    };
    format!(".{method}::<{migrator}>()")
}

/// The tokens of an item as its file writes them.
pub fn tokens_of(item: &impl Spanned) -> Option<TokenStream> {
    item.span().source_text()?.parse().ok()
}

/// Refuses a struct that `by`, such as `the test`, cannot name, because another crate cannot reach it.
pub fn refuse_private(one: &Implemented, by: &str) -> Result<(), String> {
    match one.is_public {
        true => Ok(()),
        false => Err(format!(
            "`{}` is not `pub` up to the root of the library, so {by} cannot name it. Nothing was changed. Write \
             `pub` before the struct and before each `mod` above it",
            one.path
        )),
    }
}

/// Collects each `.migrations::<..>` and `.migrator::<..>` among the tokens, however deep, in the order they are
/// written: whether it runs at the start, and the segments of the type.
fn migrator_calls(stream: TokenStream, found: &mut Vec<(bool, Vec<String>)>) {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    for (at, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Group(group) if group.delimiter() != Delimiter::None => {
                migrator_calls(group.stream(), found);
            }
            TokenTree::Punct(dot) if dot.as_char() == '.' => {
                let mut rest = tokens.iter().skip(at + 1);
                let at_start = match rest.next() {
                    Some(TokenTree::Ident(name)) if name == "migrations" => true,
                    Some(TokenTree::Ident(name)) if name == "migrator" => false,
                    _ => continue,
                };
                let turbofish: String = rest.by_ref().take(3).map(ToString::to_string).collect();
                if turbofish == "::<" {
                    let mut rest = rest
                        .take_while(
                            |token| !matches!(token, TokenTree::Punct(p) if p.as_char() == '>'),
                        )
                        .peekable();
                    // A leading `::` is an empty first segment: another crate.
                    let mut path = Vec::new();
                    if matches!(rest.peek(), Some(TokenTree::Punct(p)) if p.as_char() == ':') {
                        path.push(String::new());
                    }
                    path.extend(rest.filter_map(|token| match token {
                        TokenTree::Ident(name) => Some(name.to_string()),
                        _ => None,
                    }));
                    found.push((at_start, path));
                }
            }
            _ => {}
        }
    }
}

/// How many databases the library declares, those included whose type is not found.
fn count_databases(library: &Crate) -> usize {
    let (markers, unknown) = implementations(library, "ModuleOptions");
    let is_database = |one: &&Implemented| one.blocks.iter().any(|block| is_options(block));
    markers.iter().filter(is_database).count()
        + unknown.iter().filter(|one| is_options(one.block)).count()
}

/// Keeps of `found` the `Migrator` that the options of `marker` name with `written`. Fails unless exactly one is left.
/// Where the sources do not say what the path names, its last name decides, but only with one database.
fn keep_named(
    library: &Crate,
    found: &mut Vec<Implemented>,
    marker: &Marker,
    written: &[String],
    has_several: bool,
) -> Result<(), String> {
    let Some((name, above)) = written.split_last() else {
        return Ok(());
    };
    match resolve(library, marker.module, &marker.imports, written) {
        Place::Here(path) => found.retain(|one| one.path == path),
        Place::Elsewhere => {
            return Err(format!(
                "`{}` runs the migrations of `{}`, which is of another crate, and pravel changes only the `Migrator` \
                 of this library. Nothing was changed. Write the migration in that crate by hand, or name the \
                 `Migrator` of this library by its full path, `crate::..::{name}`",
                marker.name,
                written.join("::").trim_start_matches("::")
            ));
        }
        Place::Unclear => {
            found.retain(|one| one.name == *name && !has_several);
            if found.len() > 1 {
                // Several of the name: the path that the options write has to tell which.
                let above: String = above
                    .iter()
                    .filter(|part| !matches!(part.as_str(), "" | "crate" | "self" | "super"))
                    .map(|part| format!("::{part}"))
                    .collect();
                let end = format!("{above}::{name}");
                found.retain(|one| one.path.ends_with(&end));
            }
        }
    }
    if found.len() != 1 {
        return Err(format!(
            "`{}` runs the migrations of `{name}`, but the library has not exactly one `impl MigratorTrait` that \
             this names. Nothing was changed. Write its full path there, `crate::..::{name}`",
            marker.name
        ));
    }
    Ok(())
}

/// Says why the migrator `path` is not for `marker`, whose options name none, in a library with several databases: it
/// could be that of another one.
fn not_named(library: &Crate, marker: &Marker, path: &str) -> String {
    let (markers, _) = implementations(library, "ModuleOptions");
    let other = markers
        .iter()
        .filter(|one| one.path != marker.path && one.blocks.iter().any(|block| is_options(block)))
        .map(Marker::of)
        .find(|other| {
            other.runs.as_ref().is_some_and(|written| {
                matches!(resolve(library, other.module, &other.imports, written),
                    Place::Here(its) if its == path)
            })
        });
    let whose = match other {
        Some(other) => format!("is the migrator of `{}`", other.name),
        None => "can be the migrator of another database".to_owned(),
    };
    let name = &marker.name;
    format!(
        "`{path}` {whose}, and pravel sees no migrator in the options of `{name}`, so the migration could be \
         registered for the wrong database. Nothing was changed. If `{path}` is for `{name}`, write \
         `.migrations::<{path}>()` in its `impl ModuleOptions`; else write another `impl MigratorTrait` and name that \
         there"
    )
}

/// Chooses the `Migrator`: the one that the options of the marker run, else the only one of the library. `None` when the
/// library has none, and one has to be written. Returns its file relative to `dir`, the folder of the
/// package, and its path (rule GR7). With several databases, one whose options name none gets no `Migrator` that is
/// there already.
pub fn migrator(
    library: &Crate,
    dir: &Path,
    marker: Option<&Marker>,
) -> Result<Option<(PathBuf, String)>, String> {
    let (mut found, unknown) = implementations(library, "MigratorTrait");
    // The one that the database names is settled; anything else has to be seen whole.
    let is_named = marker.and_then(|one| one.runs.as_ref()?.last());
    if !found.iter().any(|one| Some(&one.name) == is_named) {
        refuse_unknown(&unknown, dir, "MigratorTrait")?;
    }
    let has_several = count_databases(library) > 1;
    if let Some(marker) = marker
        && let Some(written) = &marker.runs
    {
        keep_named(library, &mut found, marker, written, has_several)?;
    }
    let Some(one) = found.first() else {
        for taken in ["src/migrations", "src/migrations.rs"] {
            if dir.join(taken).symlink_metadata().is_ok() {
                return Err(format!(
                    "`{taken}` exists, but the library declares no `impl MigratorTrait`. Nothing was changed. Write \
                     one there, or move `{taken}` away"
                ));
            }
        }
        return Ok(None);
    };
    if found.len() > 1 {
        let paths: Vec<&str> = found.iter().map(|one| one.path.as_str()).collect();
        return Err(format!(
            "the library has several migrators: {}. Nothing was changed. Name one in `.migrations::<..>()` of the \
             options of the database",
            paths.join(", ")
        ));
    }
    if has_several
        && let Some(marker) = marker
        && marker.runs.is_none()
    {
        return Err(not_named(library, marker, &one.path));
    }
    let file = inside(dir, one.file)
        .ok_or_else(|| {
            format!(
                "`{}` is in a file outside this package, which pravel does not change. Nothing was changed",
                one.path
            )
        })?;
    Ok(Some((file.to_owned(), one.path.clone())))
}

/// Returns `file` relative to the folder `dir` of the package, or `None` when it is not inside it: `#[path]` can name
/// a file anywhere, and pravel changes none outside the package.
pub fn inside<'a>(dir: &Path, file: &'a Path) -> Option<&'a Path> {
    file.strip_prefix(dir).ok().filter(|file| {
        file.components()
            .all(|part| matches!(part, Component::Normal(_)))
    })
}

/// The folder in which `mod name;` of `file` looks for the module.
pub fn module_folder(file: &Path) -> PathBuf {
    let parent = file.parent().unwrap_or(Path::new(""));
    match file.file_name().and_then(|name| name.to_str()) {
        Some("mod.rs" | "lib.rs" | "main.rs") => parent.to_owned(),
        _ => file.with_extension(""),
    }
}

/// A relative path with `/` between its parts, as the command prints it.
pub fn slashed(path: &Path) -> String {
    let parts: Vec<_> = path.iter().map(|part| part.to_string_lossy()).collect();
    parts.join("/")
}

/// The time of `now` in UTC as `20261230_101500`, which names a migration.
pub fn stamp(now: SystemTime) -> String {
    let seconds = now
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs());
    let (days, seconds) = (seconds / 86_400, seconds % 86_400);
    // The date of a day since 1970 in the Gregorian calendar, counted in eras of 400 years that begin on 1 March.
    let days = days + 719_468;
    let (era, day) = (days / 146_097, days % 146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let of_year = day - (365 * year + year / 4 - year / 100);
    // Months from March.
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    let year = year + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}{month:02}{day:02}_{:02}{:02}{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    )
}

/// Refuses when `src/lib.rs` has a `mod` or an item of the name `module` that would keep the new folder of the new
/// `what` from being compiled.
pub fn refuse_mod(cwd: &Path, module: &str, what: &str) -> Result<(), String> {
    refuse_unusual_mod(cwd, "src/lib.rs", module, what).map_err(|_| {
        format!(
            "`src/lib.rs` has a `{module}` that is not the folder `src/{module}`, so the new {what} would not be \
             compiled. Nothing was changed. Rename it, or write `pub mod {module};`"
        )
    })
}

/// Tells whether every step can be applied to `file`.
pub fn can_apply(cwd: &Path, file: &str, steps: &[Step]) -> bool {
    std::fs::read_to_string(cwd.join(file)).is_ok_and(|text| {
        steps
            .iter()
            .try_fold(text, |text, step| step.apply(&text))
            .is_ok()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The name of a migration has the time in UTC.
    #[test]
    fn the_time_of_a_migration() {
        for (seconds, expected) in [
            (0, "19700101_000000"),
            (951_782_400, "20000229_000000"),
            (1_798_625_700, "20261230_101500"),
            (4_107_542_399, "21000228_235959"),
        ] {
            let time = UNIX_EPOCH + std::time::Duration::from_secs(seconds);
            assert_eq!(stamp(time), expected);
        }
    }

    /// GR8: the folder of the migration is the one that `mod` of the file of the migrator looks into.
    #[test]
    fn the_folder_of_a_migration() {
        for (file, folder) in [
            ("src/migrations/mod.rs", "src/migrations"),
            ("src/schema.rs", "src/schema"),
            ("src/lib.rs", "src"),
        ] {
            assert_eq!(slashed(&module_folder(Path::new(file))), folder);
        }
    }
}
