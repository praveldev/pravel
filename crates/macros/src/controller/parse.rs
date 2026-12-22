//! Reads the route methods of a controller and removes their inert attributes.

use proc_macro2::TokenStream;
use quote::ToTokens;
use syn::{
    Attribute, Expr, ExprLit, FnArg, Ident, ImplItem, ImplItemFn, ItemImpl, Lit, Meta,
    MetaNameValue, Receiver, ReturnType, Type, parse_quote_spanned,
};

use super::{
    attributes::{Decorations, Inert, Kind, expand_named_sources, take_inert},
    infer::add_sources,
    params::{Handler, Param, take_param},
    version::Version,
};
use crate::support::{
    Errors, carried_attributes, display, first_type_argument, is_self, type_name, unbraced,
    ungrouped,
};

/// Largest number of route parameters, the size of the tuples `pravel-core` supports.
const MAX_PARAMS: usize = 8;

/// What starts a route.
pub enum Trigger {
    /// An HTTP request.
    Http {
        /// `get`, `post` and so on, which is also the name of the builder function.
        method: Ident,
        path: Option<Expr>,
    },
    /// A message or an event.
    Message {
        /// `message_pattern` or `event_pattern`, which is also the name of the builder function.
        function: Ident,
        pattern: Expr,
    },
    /// Whatever the expression in `#[route(expression)]` says.
    Built(Expr),
}

/// A route method.
pub struct Route {
    pub name: Ident,
    pub trigger: Trigger,
    /// Attributes for the statement that adds the route, such as the `#[cfg]` of the method.
    pub carried: Vec<TokenStream>,
    pub decorations: Decorations,
    pub http_code: Option<Expr>,
    pub version: Option<Version>,
    pub params: Vec<Param>,
    /// Whether the method takes `&self` rather than `self: Arc<Self>`.
    pub by_reference: bool,
    pub is_async: bool,
    /// The return type, or `()` at the method name when there is none.
    pub output: Type,
    /// The lines of its `///`, or `None` when there are none.
    pub comment: Option<String>,
}

/// Removes the inert attributes from every method and returns the valid routes in source order.
///
/// `path` is the one of the controller, `has_microservices` the state of the feature `microservices`.
pub fn take_routes(
    block: &mut ItemImpl,
    path: Option<&Expr>,
    has_microservices: bool,
    errors: &mut Errors,
) -> Vec<Route> {
    let self_ty = &block.self_ty;
    let methods = block.items.iter_mut().filter_map(|item| match item {
        ImplItem::Fn(method) => Some(method),
        _ => None,
    });
    methods
        .filter_map(|method| take_route(method, self_ty, path, has_microservices, errors))
        .collect()
}

/// Reads one method. Returns `None` for a method without a route or with an error, which is reported.
fn take_route(
    method: &mut ImplItemFn,
    self_ty: &Type,
    path: Option<&Expr>,
    has_microservices: bool,
    errors: &mut Errors,
) -> Option<Route> {
    let mut own = Errors::default();
    let mut inert = take_inert(&mut method.attrs, &mut own);
    let position = inert.iter().position(|one| one.kind.is_route());
    let route = position.map(|position| inert.remove(position));
    let route = match route {
        Some(route) if method.sig.ident != "new" => route,
        route => {
            if let Some(route) = route {
                let message = format!(
                    "`new` is the constructor and cannot be a route. Remove `#[{}]`, or rename the method",
                    route.name
                );
                own.push(&route.attribute, message);
            }
            // After another error these would only repeat it.
            let has_reason = !own.is_empty();
            let unused = reject_without_route(method, &inert);
            if !has_reason {
                own = unused;
            }
            errors.extend(own);
            return None;
        }
    };

    let is_message = route.kind == Kind::Message;
    if is_message {
        check_feature(&route, has_microservices, &mut own);
    }
    let mut decorations = Decorations::default();
    let mut http_code = None;
    let mut version = None;
    let mut has_version = false;
    for one in &inert {
        match one.kind {
            Kind::Route | Kind::Message | Kind::Built
                if (one.kind == Kind::Built) != (route.kind == Kind::Built) =>
            {
                let other = if one.kind == Kind::Built { &route } else { one };
                let name = &other.name;
                let message =
                    format!("a method has one route attribute. Remove `#[{name}]` or `#[route]`");
                own.push(&one.attribute, message);
            }
            Kind::Route | Kind::Message | Kind::Built => own.push(
                &one.attribute,
                "a method has one route. Remove this attribute, or add another method",
            ),
            Kind::HttpCode if is_message => own.push(
                &one.attribute,
                "a message has no HTTP status. Remove `#[http_code]`",
            ),
            Kind::HttpCode if http_code.is_some() => {
                own.push(&one.attribute, "`#[http_code]` is given twice. Remove one");
            }
            Kind::HttpCode => http_code = read_http_code(one, &mut own),
            Kind::Version if is_message => {
                own.push(&one.attribute, "`#[version]` is for HTTP routes");
            }
            Kind::Version if has_version => own.push(
                &one.attribute,
                "`#[version]` is given twice. List all versions in one attribute",
            ),
            Kind::Version => {
                version = Version::read(one, &mut own);
                has_version = true;
            }
            Kind::Source => {
                let message = format!("`#[{}]` belongs on a parameter of the method", one.name);
                own.push(&one.attribute, message);
            }
            Kind::Use | Kind::Metadata | Kind::Apply => {
                decorations.add(one, &mut own);
            }
        }
    }

    let by_reference = check_method(method, self_ty, &mut own);
    let trigger = read_trigger(&route, &mut own);
    for argument in &mut method.sig.inputs {
        if let FnArg::Typed(parameter) = argument {
            expand_named_sources(&mut parameter.attrs, &mut own);
        }
    }
    if !is_message {
        add_sources(method, path, trigger.as_ref(), &mut own);
    }
    let params = take_params(method, route.kind, &mut own);
    if !own.is_empty() {
        errors.extend(own);
        return None;
    }
    Some(Route {
        name: method.sig.ident.clone(),
        trigger: trigger?,
        carried: carried_attributes(&method.attrs),
        decorations,
        http_code,
        version,
        params,
        by_reference,
        is_async: method.sig.asyncness.is_some(),
        output: match &method.sig.output {
            ReturnType::Type(_, ty) => (**ty).clone(),
            ReturnType::Default => parse_quote_spanned!(method.sig.ident.span()=> ()),
        },
        comment: read_comment(&method.attrs),
    })
}

/// Joins the lines of the `///` of a method. Text from a macro, such as `#[doc = include_str!(..)]`, is left out.
fn read_comment(attributes: &[Attribute]) -> Option<String> {
    let lines = attributes.iter().filter_map(|one| match &one.meta {
        Meta::NameValue(MetaNameValue {
            path,
            value:
                Expr::Lit(ExprLit {
                    lit: Lit::Str(line),
                    ..
                }),
            ..
        }) if path.is_ident("doc") => Some(line.value()),
        _ => None,
    });
    let lines: Vec<_> = lines.collect();
    (!lines.is_empty()).then(|| lines.join("\n"))
}

/// Removes the inert attributes from the parameters of a method that is not a route, and returns an error for each of
/// them and of `inert`.
fn reject_without_route(method: &mut ImplItemFn, inert: &[Inert]) -> Errors {
    let mut errors = Errors::default();
    let name = method.sig.ident.to_string();
    let message = format!("`{name}` has no route. Add `#[get]` or another method attribute");
    for one in inert {
        errors.push(&one.attribute, &message);
    }
    for parameter in &mut method.sig.inputs {
        let attributes = match parameter {
            FnArg::Receiver(receiver) => &mut receiver.attrs,
            FnArg::Typed(parameter) => &mut parameter.attrs,
        };
        for one in take_inert(attributes, &mut errors) {
            errors.push(&one.attribute, &message);
        }
    }
    errors
}

/// Tells whether the constructor of a block carries a route attribute.
pub fn is_constructor_a_route(block: &ItemImpl) -> bool {
    block.items.iter().any(|item| match item {
        ImplItem::Fn(method) => method.sig.ident == "new" && is_route(method),
        _ => false,
    })
}

/// Tells whether a method carries a route attribute.
pub fn is_route(method: &ImplItemFn) -> bool {
    let inert = take_inert(&mut method.attrs.clone(), &mut Errors::default());
    inert.iter().any(|one| one.kind.is_route())
}

/// Reports a message handler when the feature `microservices` is off, since `pravel` then lacks its builder functions.
fn check_feature(route: &Inert, is_enabled: bool, errors: &mut Errors) {
    if is_enabled {
        return;
    }
    let message = format!(
        "`#[{}]` needs the feature `microservices`: `pravel = {{ version = \"..\", features = [\"microservices\"] }}`",
        route.name
    );
    errors.push(&route.attribute, message);
}

/// Reads what starts a route. Returns `None` after reporting arguments that it cannot read.
fn read_trigger(route: &Inert, errors: &mut Errors) -> Option<Trigger> {
    let function = route.attribute.path().segments.last()?.ident.clone();
    if route.kind == Kind::Message {
        let pattern = read_pattern(route, errors)?;
        return Some(Trigger::Message { function, pattern });
    }
    if route.kind == Kind::Built {
        let start = route.arguments::<Expr>().map(unbraced);
        if start.is_err() {
            let message =
                "`#[route]` needs the start of a route: `#[route(RouteBuilder::get(\"cats\"))]`";
            errors.push(&route.attribute, message);
        }
        return start.ok().map(Trigger::Built);
    }
    let method = if route.name == "sse" {
        Ident::new("get", function.span())
    } else {
        function
    };
    let path = read_path(route, errors)?;
    Some(Trigger::Http { method, path })
}

/// Reads the pattern of `#[message_pattern(pattern)]`. Returns `None` after reporting an error.
fn read_pattern(route: &Inert, errors: &mut Errors) -> Option<Expr> {
    let pattern = route.arguments::<Expr>().map(unbraced);
    if pattern.is_err() {
        let name = &route.name;
        let example = if name == "event_pattern" {
            "user_created"
        } else {
            "sum"
        };
        let message = format!("`#[{name}]` needs one pattern: `#[{name}(\"{example}\")]`");
        errors.push(&route.attribute, message);
    }
    pattern.ok()
}

/// Reads the optional path of `#[get("path")]`. Returns `None` after reporting an error.
fn read_path(route: &Inert, errors: &mut Errors) -> Option<Option<Expr>> {
    if matches!(route.attribute.meta, syn::Meta::Path(_)) {
        return Some(None);
    }
    if route
        .attribute
        .meta
        .require_list()
        .is_ok_and(|list| list.tokens.is_empty())
    {
        return Some(None);
    }
    let path = route.arguments::<Expr>().map(unbraced);
    if path.is_err() {
        let name = &route.name;
        let message = format!("`#[{name}]` takes at most a path: `#[{name}(\":id\")]`");
        errors.push(&route.attribute, message);
    }
    path.ok().map(Some)
}

/// Reads the status of `#[http_code(status)]`.
fn read_http_code(inert: &Inert, errors: &mut Errors) -> Option<Expr> {
    const MESSAGE: &str = "write a `StatusCode`, such as `StatusCode::NO_CONTENT`";
    match inert.arguments::<Expr>().map(unbraced) {
        Ok(status) => {
            if let Expr::Lit(ExprLit {
                lit: Lit::Int(_), ..
            }) = &status
            {
                errors.push(&status, MESSAGE);
            }
            Some(status)
        }
        Err(_) => {
            errors.push(&inert.attribute, MESSAGE);
            None
        }
    }
}

/// Checks the receiver and the generics of a route method. Tells whether it takes `&self`.
fn check_method(method: &ImplItemFn, self_ty: &Type, errors: &mut Errors) -> bool {
    const MESSAGE: &str = "a route method takes `&self` or `self: Arc<Self>` and has no generics";
    if !method.sig.generics.params.is_empty() {
        errors.push(&method.sig.generics, MESSAGE);
    }
    let receiver = method.sig.inputs.first().and_then(|first| match first {
        FnArg::Receiver(receiver) => Some(receiver),
        FnArg::Typed(_) => None,
    });
    let by_reference = receiver.and_then(|receiver| takes_reference(receiver, self_ty));
    if by_reference.is_none() {
        // Without a receiver, it is `new`, which is reported, or it has been given one.
        errors.push(receiver, MESSAGE);
    }
    by_reference.unwrap_or_default()
}

/// Returns `true` for `&self`, `false` for `self: Arc<Self>` and `None` for any other receiver.
fn takes_reference(receiver: &Receiver, self_ty: &Type) -> Option<bool> {
    match ungrouped(&receiver.ty) {
        Type::Reference(reference) if reference.mutability.is_none() => {
            is_self(&reference.elem, self_ty).then_some(true)
        }
        ty => {
            let is_arc = type_name(ty).is_some_and(|name| name == "Arc")
                && first_type_argument(ty).is_some_and(|inner| is_self(inner, self_ty));
            is_arc.then_some(false)
        }
    }
}

/// Reads the parameters after the receiver and removes their inert attributes.
fn take_params(method: &mut ImplItemFn, kind: Kind, errors: &mut Errors) -> Vec<Param> {
    let is_message = kind == Kind::Message;
    let handler = Handler {
        name: &method.sig.ident,
        is_message,
        is_open: kind == Kind::Built,
    };
    let mut params = Vec::new();
    let mut count = 0;
    for argument in &mut method.sig.inputs {
        let parameter = match argument {
            FnArg::Receiver(receiver) => {
                for one in take_inert(&mut receiver.attrs, errors) {
                    let message = format!(
                        "`#[{}]` cannot be on `self`. Move it to another parameter",
                        one.name
                    );
                    errors.push(&one.attribute, message);
                }
                continue;
            }
            FnArg::Typed(parameter) => parameter,
        };
        params.extend(take_param(parameter, &handler, errors));
        count += 1;
        if count == MAX_PARAMS + 1 {
            let shown = display(&*parameter);
            let message = if is_message {
                format!(
                    "a handler takes at most 8 parameters. Group `{shown}` and others in one `#[payload]` struct"
                )
            } else {
                format!(
                    "a route takes at most 8 parameters. Group `{shown}` and others in one `#[query]` or `#[body]` struct"
                )
            };
            errors.push(parameter.to_token_stream(), message);
        }
    }
    params
}
