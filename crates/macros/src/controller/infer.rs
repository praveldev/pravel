//! Finds out where the parameters of an HTTP route without a source attribute come from.
//!
//! The result is the attribute that the user could have written, so everything after this step is the same for both.

use quote::quote_spanned;
use syn::{
    Expr, ExprLit, FnArg, Ident, ImplItemFn, Lit, LitStr, Pat, PatType, Type, ext::IdentExt,
    parse_quote_spanned, spanned::Spanned,
};

use super::{
    attributes::{Kind, take_inert},
    params::{NameAndPipes, explain_shared},
    parse::Trigger,
};
use crate::support::{Errors, at, display, first_type_argument, type_name};

/// Types that hold one value, which cannot be read from a whole query or body.
const SINGLE: [&str; 18] = [
    "String", "bool", "char", "Uuid", "i8", "i16", "i32", "i64", "i128", "isize", "u8", "u16",
    "u32", "u64", "u128", "usize", "f32", "f64",
];

/// Tells whether a type with this name holds one value.
pub fn is_single_value(name: &Ident) -> bool {
    SINGLE.iter().any(|single| name == single)
}

/// What the macro knows about the path of a route.
#[derive(Default)]
struct RoutePath {
    /// Names of `:id` and `*rest`.
    names: Vec<String>,
    /// Names of `:id` that no parameter reads yet.
    unread: Vec<String>,
    /// Whether a part of the path is not a string literal.
    is_unknown: bool,
}

impl RoutePath {
    /// Adds the path of the controller or of the method.
    fn add(&mut self, path: &Expr) {
        let text = match path {
            Expr::Group(group) => return self.add(&group.expr),
            Expr::Lit(ExprLit {
                lit: Lit::Str(text),
                ..
            }) => text.value(),
            _ => {
                self.is_unknown = true;
                return;
            }
        };
        for segment in text.split('/') {
            if let Some(name) = segment.strip_prefix([':', '*']) {
                self.names.push(name.to_owned());
            }
            self.unread
                .extend(segment.strip_prefix(':').map(str::to_owned));
        }
    }

    /// Notes that a parameter reads `name`.
    fn read(&mut self, name: &str) {
        self.unread.retain(|known| known != name);
    }
}

/// Gives every parameter without a source the attribute that says where it comes from, and reports those for which
/// that is not clear.
///
/// A reported parameter gets an attribute too, so that nothing reports it again. That is all that happens without a
/// `trigger`, whose error is already reported.
pub fn add_sources(
    method: &mut ImplItemFn,
    controller_path: Option<&Expr>,
    trigger: Option<&Trigger>,
    errors: &mut Errors,
) {
    let mut path = RoutePath::default();
    let (verb, route_path) = match trigger {
        Some(Trigger::Http { method, path }) => (method.to_string(), path.as_ref()),
        _ => ("route".to_owned(), None),
    };
    path.is_unknown = verb == "route";
    for part in controller_path.into_iter().chain(route_path) {
        path.add(part);
    }
    let whole = match verb.as_str() {
        "get" | "delete" | "head" => Some("query"),
        "post" | "put" | "patch" => Some("body"),
        _ => None,
    };
    // The parameter that an attribute already makes the whole query or body.
    let mut taken = None;
    let mut is_readable = trigger.is_some();
    let mut left = Vec::new();
    for argument in &mut method.sig.inputs {
        let FnArg::Typed(parameter) = argument else {
            continue;
        };
        let mut conditional = Errors::default();
        let mut inert = take_inert(&mut parameter.attrs.clone(), &mut conditional);
        is_readable &= conditional.is_empty();
        inert.retain(|one| one.kind == Kind::Source);
        for one in &inert {
            match one.arguments::<NameAndPipes>() {
                Ok(NameAndPipes {
                    name: Some(name), ..
                }) if one.name == "param" => {
                    path.read(&name.value());
                }
                Ok(NameAndPipes { name: None, .. })
                    if whole.is_some_and(|whole| one.name == whole) =>
                {
                    taken = Some(shown(&parameter.pat));
                }
                _ => {}
            }
        }
        if !inert.is_empty() {
            continue;
        }
        let name = name_of(&parameter.pat).unwrap_or_default();
        if path.names.contains(&name) {
            path.read(&name);
            add_source(parameter, "param", Some(&name));
        } else {
            left.push(parameter);
        }
    }

    let mut objects = Vec::new();
    let mut has_error = !is_readable;
    for parameter in left {
        match check_left(parameter, &path, &verb, whole, taken.as_deref()) {
            Ok(()) => objects.push(parameter),
            Err(message) => {
                if is_readable {
                    errors.push(&*parameter, message);
                }
                has_error = true;
                add_source(parameter, "query", None);
            }
        }
    }
    let whole = whole.unwrap_or("query");
    if !has_error && let Some(message) = check_objects(&objects, &path, whole) {
        let place = objects.get(1).or(objects.first());
        errors.push(place.map(|one| &**one), message);
    }
    for parameter in objects {
        add_source(parameter, whole, None);
    }
}

/// Checks a parameter that is not in the path. Fails with a message when it cannot be the `whole` query or body, which
/// the parameter `taken` may be already.
fn check_left(
    parameter: &PatType,
    path: &RoutePath,
    verb: &str,
    whole: Option<&str>,
    taken: Option<&str>,
) -> Result<(), String> {
    let name = name_of(&parameter.pat);
    let shown = shown(&parameter.pat);
    if type_name(&parameter.ty).is_some_and(|ty| ty == "ExecutionContext") {
        return Err(format!("add `#[context]` to `{shown}`"));
    }
    if let Some(message) = explain_shared(&parameter.ty, &shown) {
        return Err(message);
    }
    let is_single = is_single(&parameter.ty);
    let reason = match (whole, path.unread.first()) {
        _ if name.is_none() => "it has no name".to_owned(),
        _ if verb == "route" => "`#[route]` can be of any kind".to_owned(),
        _ if path.is_unknown => "the path is not a string literal".to_owned(),
        (_, Some(first)) if is_single => {
            let unread = list(path.unread.iter().map(|name| format!(":{name}")));
            return Err(format!(
                "`{shown}` is not in the path, which has {unread}. Rename it to `{first}`, or add `#[param(\"{first}\")]`"
            ));
        }
        (None, _) => format!("`#[{verb}]` can have a query and a body"),
        (Some(whole), _) if is_single => {
            return Err(format!(
                "`{shown}` is a single value. Add `#[{whole}(\"{shown}\")]`, or read the whole {whole} into a struct"
            ));
        }
        (Some(whole), _) => {
            let Some(taken) = taken else {
                return Ok(());
            };
            let other = if whole == "body" { "query" } else { "body" };
            return Err(format!(
                "`{taken}` is already the {whole}. Add `#[{other}]`, `#[param(..)]` or another source to `{shown}`"
            ));
        }
    };
    let key = name.as_deref().unwrap_or("id");
    Err(format!(
        "pravel cannot tell where `{shown}` comes from, because {reason}. Add `#[param(\"{key}\")]`, `#[query]`, \
         `#[body]` or another source"
    ))
}

/// Checks that one parameter at most is left for the `whole` query or body, and that the path is read. Returns what is
/// wrong.
fn check_objects(objects: &[&mut PatType], path: &RoutePath, whole: &str) -> Option<String> {
    let names = objects.iter().map(|one| display(&one.pat));
    match (objects, path.unread.first()) {
        ([], _) | ([_], None) => None,
        ([_], Some(first)) => Some(format!(
            "no parameter reads `:{first}`. Add `{first}: ..`, or mark {} with `#[{whole}]`",
            list(names)
        )),
        _ => {
            let others = if objects.len() == 2 {
                "one"
            } else {
                "all but one"
            };
            Some(format!(
                "pravel cannot tell which of {} is the {whole}. Add `#[body]`, `#[query]` or another source to \
                 {others} of them",
                list(names)
            ))
        }
    }
}

/// Adds the attribute `#[source]` or `#[source("name")]` to a parameter, at the place of its name.
fn add_source(parameter: &mut PatType, source: &str, name: Option<&str>) {
    let span = at(parameter.pat.span());
    let source = Ident::new(source, span);
    let name = name.map(|name| LitStr::new(name, span));
    let arguments = name.map(|name| quote_spanned!(span=> (#name)));
    let attribute = parse_quote_spanned!(span=> #[#source #arguments]);
    parameter.attrs.push(attribute);
}

/// Returns the name of a parameter, or `None` for another pattern.
fn name_of(pattern: &Pat) -> Option<String> {
    match pattern {
        Pat::Ident(name) if name.subpat.is_none() => Some(name.ident.unraw().to_string()),
        _ => None,
    }
}

/// Writes a parameter for a message: its name, or its pattern when it has none.
fn shown(pattern: &Pat) -> String {
    name_of(pattern).unwrap_or_else(|| display(pattern))
}

/// Tells whether a type holds one value, or an `Option` or `Vec` of them.
fn is_single(ty: &Type) -> bool {
    let Some(name) = type_name(ty).map(ToString::to_string) else {
        return false;
    };
    match name.as_str() {
        "Option" | "Vec" => first_type_argument(ty).is_some_and(is_single),
        name => SINGLE.contains(&name),
    }
}

/// Writes names in backticks: `a`, `b` and `c`.
fn list(names: impl Iterator<Item = String>) -> String {
    let mut names: Vec<_> = names.map(|name| format!("`{name}`")).collect();
    let last = names.pop().unwrap_or_default();
    if names.is_empty() {
        last
    } else {
        format!("{} and {last}", names.join(", "))
    }
}
