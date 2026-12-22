//! The inert attributes of `#[controller]`: recognising, removing and reading them.

use quote::{quote, quote_spanned};
use syn::{
    Attribute, Expr, Ident, Meta, Path, Token,
    parse::{Parse, ParseStream},
    parse_quote_spanned,
    punctuated::Punctuated,
    spanned::Spanned,
};

use crate::{
    enhancer::Enhancer,
    support::{Errors, at, display, read_cfg_attr, unbraced},
};

/// What an inert attribute is for.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `#[get]` and the other HTTP methods, and `#[sse]`.
    Route,
    /// `#[route]`, a route that an expression starts.
    Built,
    /// `#[message_pattern]` and `#[event_pattern]`, the routes of messages.
    Message,
    /// `#[http_code]`.
    HttpCode,
    /// `#[version]`.
    Version,
    /// `#[param]` and the other sources of a parameter.
    Source,
    /// `#[use_guards]` and the like.
    Use,
    /// `#[set_metadata]`.
    Metadata,
    /// `#[apply]`.
    Apply,
}

/// An inert attribute removed from the user's code.
pub struct Inert {
    pub kind: Kind,
    pub name: String,
    pub attribute: Attribute,
}

impl Kind {
    /// Tells whether the attribute turns a method into a route.
    pub fn is_route(self) -> bool {
        matches!(self, Self::Route | Self::Message | Self::Built)
    }
}

impl Inert {
    /// Recognises an attribute by its name, with or without `pravel::` in front.
    fn read(attribute: &Attribute) -> Option<Self> {
        let (kind, name) = read_name(attribute.path())?;
        Some(Self {
            kind,
            name,
            attribute: attribute.clone(),
        })
    }

    /// Parses what stands between the parentheses. Without parentheses `T` sees no tokens.
    pub fn arguments<T: Parse>(&self) -> syn::Result<T> {
        match &self.attribute.meta {
            Meta::Path(_) => syn::parse2(proc_macro2::TokenStream::new()),
            _ => self.attribute.parse_args(),
        }
    }
}

/// Returns the kind and the name of an inert attribute, written with or without `pravel::` in front.
fn read_name(path: &Path) -> Option<(Kind, String)> {
    let name = path.segments.last()?.ident.to_string();
    let is_ours = match path.segments.len() {
        1 => true,
        2 => path.segments.first()?.ident == "pravel",
        _ => false,
    };
    let kind = match name.as_str() {
        "get" | "post" | "put" | "patch" | "delete" | "all" | "options" | "head" | "sse" => {
            Kind::Route
        }
        "route" => Kind::Built,
        "apply" => Kind::Apply,
        "message_pattern" | "event_pattern" => Kind::Message,
        "http_code" => Kind::HttpCode,
        "version" => Kind::Version,
        "param" | "query" | "body" | "header" | "payload" | "ctx" | "context" | "custom"
        | "request_scoped" => Kind::Source,
        "use_guards" | "use_interceptors" | "use_pipes" | "use_filters" => Kind::Use,
        "set_metadata" => Kind::Metadata,
        _ => return None,
    };
    is_ours.then_some((kind, name))
}

/// Tells whether an attribute of a parameter is neither of pravel nor of Rust, so that it names a source of the user.
fn is_named_source(path: &Path) -> bool {
    // The last two are of `#[gateway]`, so rustc does not find them here.
    const NAMES: [&str; 10] = [
        "allow",
        "cfg",
        "cfg_attr",
        "deny",
        "doc",
        "expect",
        "forbid",
        "warn",
        "message_body",
        "connected_socket",
    ];
    const CRATES: [&str; 6] = [
        "clippy",
        "diagnostic",
        "miri",
        "pravel_websockets",
        "rust_analyzer",
        "rustfmt",
    ];
    let known = if path.segments.len() == 1 {
        &NAMES[..]
    } else {
        &CRATES[..]
    };
    let first = path.segments.first();
    read_name(path).is_none()
        && !first.is_some_and(|one| known.iter().any(|name| one.ident == name))
}

/// Writes `#[current_user]` on a parameter as `#[custom(current_user())]`, and `#[auth::claim("sub")]` as
/// `#[custom(auth::claim("sub"))]`.
pub fn expand_named_sources(attributes: &mut [Attribute], errors: &mut Errors) {
    for attribute in attributes {
        let path = attribute.path();
        let nested = read_cfg_attr(&attribute.meta).map(|(_, metas)| metas);
        let mut nested = nested.iter().flatten();
        let call = if let Some(source) = nested.find(|meta| is_named_source(meta.path())) {
            let name = display(source.path());
            errors.push(&*attribute, in_cfg_attr(&name));
            // Keeps the parameter from being reported again.
            quote!(())
        } else if is_named_source(path) {
            let arguments = match &attribute.meta {
                Meta::Path(_) => None,
                Meta::List(list) => Some(&list.tokens),
                Meta::NameValue(_) => {
                    let name = display(path);
                    let message =
                        format!("a source is a function: write `#[{name}]` or `#[{name}(..)]`");
                    errors.push(&*attribute, message);
                    None
                }
            };
            quote_spanned!(at(attribute.span())=> #path(#arguments))
        } else {
            continue;
        };
        *attribute = parse_quote_spanned!(at(attribute.span())=> #[custom(#call)]);
    }
}

/// Returns the error for an attribute inside `#[cfg_attr]`.
fn in_cfg_attr(name: &str) -> String {
    format!(
        "`#[{name}]` is not supported inside `#[cfg_attr]`. Write the method or the `impl` block twice, each under its \
         own `#[cfg]`"
    )
}

/// Returns the name of the first inert attribute inside a `#[cfg_attr]`, also one that holds another `#[cfg_attr]`.
fn read_conditional(meta: &Meta) -> Option<String> {
    let (_, metas) = read_cfg_attr(meta)?;
    metas.iter().find_map(|meta| {
        let name = read_name(meta.path()).map(|(_, name)| name);
        name.or_else(|| read_conditional(meta))
    })
}

/// Removes the inert attributes from `attributes` and returns them in order.
///
/// One inside `#[cfg_attr]` is reported: whether it applies is decided after the macro ran. That concerns methods and
/// parameters; on the block itself, rustc has already replaced it.
pub fn take_inert(attributes: &mut Vec<Attribute>, errors: &mut Errors) -> Vec<Inert> {
    let mut taken = Vec::new();
    attributes.retain(|attribute| {
        if let Some(name) = read_conditional(&attribute.meta) {
            errors.push(attribute, in_cfg_attr(&name));
            return false;
        }
        let inert = Inert::read(attribute);
        let keep = inert.is_none();
        taken.extend(inert);
        keep
    });
    taken
}

/// Enhancers and metadata of a controller or a route, in the order they are written.
#[derive(Default)]
pub struct Decorations(pub Vec<Decoration>);

/// One attribute that adds enhancers or metadata.
pub enum Decoration {
    /// A `use_*` attribute.
    Use {
        /// Name of the attribute, which is also the name of the builder function.
        function: Ident,
        enhancers: Vec<Enhancer>,
    },
    /// `#[set_metadata(KEY, value)]`.
    Metadata(Metadata),
    /// `#[apply(decorators)]`.
    Apply(Expr),
}

/// The arguments of `#[set_metadata]`.
pub struct Metadata {
    pub key: Expr,
    pub value: Expr,
}

impl Parse for Metadata {
    /// Reads a key and a value.
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let key = input.parse().map(unbraced)?;
        input.parse::<Token![,]>()?;
        let value = input.parse().map(unbraced)?;
        input.parse::<Option<Token![,]>>()?;
        Ok(Self { key, value })
    }
}

/// A comma-separated list of enhancers.
pub struct EnhancerList(pub Vec<Enhancer>);

impl Parse for EnhancerList {
    /// Reads enhancers up to the end of the input.
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let list = Punctuated::<Enhancer, Token![,]>::parse_terminated(input)?;
        Ok(Self(list.into_iter().collect()))
    }
}

impl Decorations {
    /// Removes and reads the decorations of a controller. Other inert attributes are errors there.
    pub fn take(attributes: &mut Vec<Attribute>, errors: &mut Errors) -> Self {
        let mut decorations = Self::default();
        for inert in take_inert(attributes, errors) {
            if !decorations.add(&inert, errors) {
                let name = &inert.name;
                let hint = if inert.kind == Kind::Version {
                    ". Write `#[controller(\"cats\", version = \"1\")]`"
                } else {
                    ""
                };
                let message =
                    format!("`#[{name}]` belongs on a route method, not on the controller{hint}");
                errors.push(&inert.attribute, message);
            }
        }
        decorations
    }

    /// Reads one attribute. Returns `false` when it adds neither enhancers nor metadata.
    pub fn add(&mut self, inert: &Inert, errors: &mut Errors) -> bool {
        match inert.kind {
            Kind::Use => self.add_use(inert, errors),
            Kind::Metadata => self.add_metadata(inert, errors),
            Kind::Apply => self.add_apply(inert, errors),
            _ => return false,
        }
        true
    }

    /// Reads a `use_*` attribute.
    fn add_use(&mut self, inert: &Inert, errors: &mut Errors) {
        let name = &inert.name;
        let plural = name.trim_start_matches("use_");
        let is_same = |known: &Decoration| matches!(known, Decoration::Use { function, .. } if function == name);
        if self.0.iter().any(is_same) {
            let message = format!(
                "`#[{name}]` is given twice. List all {plural} in one attribute, in the order they run"
            );
            errors.push(&inert.attribute, message);
            return;
        }
        let enhancers = match inert.arguments::<EnhancerList>() {
            Ok(EnhancerList(enhancers)) => enhancers,
            Err(error) => {
                errors.add(error);
                return;
            }
        };
        if enhancers.is_empty() {
            let message =
                format!("`#[{name}]` lists no {plural}. Add at least one, or remove the attribute");
            errors.push(&inert.attribute, message);
        }
        let Some(segment) = inert.attribute.path().segments.last() else {
            return;
        };
        self.0.push(Decoration::Use {
            function: segment.ident.clone(),
            enhancers,
        });
    }

    /// Reads a `#[set_metadata]`.
    fn add_metadata(&mut self, inert: &Inert, errors: &mut Errors) {
        let Ok(metadata) = inert.arguments::<Metadata>() else {
            let message =
                "`#[set_metadata]` needs a key and a value: `#[set_metadata(ROLES, value)]`";
            errors.push(&inert.attribute, message);
            return;
        };
        let key = display(&metadata.key);
        let is_same = |known: &Decoration| matches!(known, Decoration::Metadata(known) if display(&known.key) == key);
        if self.0.iter().any(is_same) {
            let message = format!("`#[set_metadata]` is given twice for `{key}`. Remove one");
            errors.push(&inert.attribute, message);
            return;
        }
        self.0.push(Decoration::Metadata(metadata));
    }

    /// Reads an `#[apply]`.
    fn add_apply(&mut self, inert: &Inert, errors: &mut Errors) {
        match inert.arguments().map(unbraced) {
            Ok(decorators) => self.0.push(Decoration::Apply(decorators)),
            Err(_) => errors.push(
                &inert.attribute,
                "`#[apply]` needs a set of decorators: `#[apply(roles(&[Role::Admin]))]`",
            ),
        }
    }

    /// Returns all enhancers in order.
    pub fn enhancers(&self) -> impl Iterator<Item = &Enhancer> {
        let lists = self.0.iter().filter_map(|one| match one {
            Decoration::Use { enhancers, .. } => Some(enhancers),
            Decoration::Metadata(_) | Decoration::Apply(_) => None,
        });
        lists.flatten()
    }
}
