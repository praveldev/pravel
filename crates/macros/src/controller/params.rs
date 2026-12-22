//! Reads the source attribute of a route parameter and writes the builder call for it.

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, quote_spanned};
use syn::{
    Expr, Ident, LitStr, PatType, Token, Type,
    parse::{Parse, ParseStream},
    parse_quote_spanned,
    spanned::Spanned,
};

use super::attributes::{EnhancerList, Inert, Kind, take_inert};
use crate::{
    enhancer::{Classes, Enhancer},
    injectable::suggest_owned,
    support::{
        Errors, at, carried_attributes, display, first_type_argument, generated, reject_cfg,
        type_name, type_path, unbraced, ungrouped,
    },
};

/// A route parameter.
pub struct Param {
    pub ty: Type,
    /// Lint attributes for the statement that creates the source, which names the pipes.
    pub carried: Vec<TokenStream>,
    source: Source,
}

/// The method that a parameter belongs to.
pub struct Handler<'a> {
    pub name: &'a Ident,
    /// Whether it handles messages rather than HTTP requests.
    pub is_message: bool,
    /// Whether `#[route]` starts it, which may handle anything.
    pub is_open: bool,
}

/// Where the value of a parameter comes from.
enum Source {
    /// Part of the request or the message: `#[param]`, `#[query]`, `#[body]`, `#[header]` or `#[payload]`.
    Data {
        /// The builder function that reads it.
        function: Ident,
        name: Option<LitStr>,
        pipes: Vec<Enhancer>,
    },
    /// `#[context]`.
    Context(Span),
    /// `#[ctx]`, the transport's description of the message.
    MessageContext(Span),
    /// `#[custom(source)]`.
    Custom(Expr),
    /// `#[request_scoped]`: the class that is the source, `RequestScopedArg<T>`.
    RequestScoped(Enhancer),
}

/// The arguments of an attribute that reads data: an optional name, then pipes.
pub struct NameAndPipes {
    pub name: Option<LitStr>,
    pipes: Vec<Enhancer>,
}

impl Parse for NameAndPipes {
    /// Reads a string literal in first position as the name, and everything else as pipes.
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let is_name =
            input.peek(LitStr) && (input.peek2(Token![,]) || input.peek2(syn::parse::End));
        let name = if is_name { Some(input.parse()?) } else { None };
        if name.is_some() {
            input.parse::<Option<Token![,]>>()?;
        }
        let EnhancerList(pipes) = input.parse()?;
        Ok(Self { name, pipes })
    }
}

/// Reads a parameter and removes its inert attributes. Returns `None` after reporting an error.
pub fn take_param(
    parameter: &mut PatType,
    handler: &Handler<'_>,
    errors: &mut Errors,
) -> Option<Param> {
    let mut conditional = Errors::default();
    let inert = take_inert(&mut parameter.attrs, &mut conditional);
    let has_conditional = !conditional.is_empty();
    errors.extend(conditional);
    let has_no_cfg = reject_cfg(&parameter.attrs, "a parameter", "method", errors);
    // It has a message of its own for a reference.
    let is_scoped = inert.iter().any(|one| one.name == "request_scoped");
    let is_owned = is_scoped || check_owned(&parameter.ty, errors);
    let mut sources = inert.iter().filter(|one| one.kind == Kind::Source);
    let first = sources.next();
    for second in sources {
        let message = "a parameter has one source. Remove this attribute, or add another parameter";
        errors.push(&second.attribute, message);
    }
    for other in inert.iter().filter(|one| one.kind != Kind::Source) {
        let name = &other.name;
        let source = if handler.is_message {
            "payload"
        } else {
            "param"
        };
        if other.kind == Kind::Apply {
            let message = "`#[apply]` belongs on the method or the `impl` block";
            errors.push(&other.attribute, message);
            continue;
        }
        let message = format!(
            "`#[{name}]` belongs on the method. For a pipe on one parameter, write `#[{source}(\"id\", ParseIntPipe)]`"
        );
        errors.push(&other.attribute, message);
    }
    let Some(first) = first else {
        if has_conditional {
            // The source may be in the `#[cfg_attr]` that was just reported.
            return None;
        }
        let pattern = display(&parameter.pat);
        if let Some(message) = explain_shared(&parameter.ty, &pattern) {
            errors.push(&*parameter, message);
            return None;
        }
        // On other routes, `infer` has added a source or reported the parameter.
        let message = format!(
            "pravel does not know where `{pattern}` comes from. Add `#[payload]`, `#[ctx]`, `#[context]` or \
             `#[custom(..)]`"
        );
        errors.push(&*parameter, message);
        return None;
    };
    if !check_fit(first, handler, errors) {
        return None;
    }
    let source = read_source(first, &parameter.ty, errors)?;
    (is_owned && has_no_cfg).then(|| Param {
        ty: (*parameter.ty).clone(),
        carried: carried_attributes(&parameter.attrs),
        source,
    })
}

/// Reports a source that reads an HTTP request in a message handler, or the reverse. Tells whether it fits.
fn check_fit(inert: &Inert, handler: &Handler<'_>, errors: &mut Errors) -> bool {
    let attribute = inert.name.as_str();
    let reads_message = match attribute {
        "param" | "query" | "body" | "header" => false,
        "payload" | "ctx" => true,
        _ => return true,
    };
    if handler.is_open || reads_message == handler.is_message {
        return true;
    }
    let replacement = match attribute {
        "ctx" => "context",
        "payload" => "body",
        _ => "payload",
    };
    // The replacement reads the same name. `#[ctx]` takes none.
    let key = inert.arguments::<NameAndPipes>().ok();
    let key = key.and_then(|arguments| arguments.name);
    let key = key.map_or_else(String::new, |name| format!("({})", display(name)));
    let (read, handled) = if reads_message {
        ("a message", "HTTP requests")
    } else {
        ("an HTTP request", "messages")
    };
    let name = handler.name;
    let message = format!(
        "`#[{attribute}]` reads {read}, but `{name}` handles {handled}. Use `#[{replacement}{key}]`"
    );
    errors.push(&inert.attribute, message);
    false
}

/// Explains what to do with a parameter `shown` of type `Arc<_>`, which no request or message contains.
pub fn explain_shared(ty: &Type, shown: &str) -> Option<String> {
    let is_shared = type_name(ty).is_some_and(|name| name == "Arc");
    is_shared.then(|| {
        format!(
            "`{shown}` is shared, so it is not read from the request. Add `#[request_scoped]`, or make it a field of \
             the controller"
        )
    })
}

/// Reports a reference type. Tells whether the type is owned.
fn check_owned(ty: &Type, errors: &mut Errors) -> bool {
    let Type::Reference(reference) = ungrouped(ty) else {
        return true;
    };
    let owned = match display(&reference.elem).as_str() {
        "str" => "`String`".to_owned(),
        other if other.starts_with('[') => "`Vec<_>`".to_owned(),
        other => format!("`{other}`"),
    };
    errors.push(
        ty,
        format!("route parameters are owned: write {owned} or another owned type"),
    );
    false
}

/// Returns the identifier of a pipe written in lowercase, which is a name without its quotes rather than a class.
fn bare_word(pipe: &Enhancer) -> Option<&Ident> {
    let Enhancer::Class(ty) = pipe else {
        return None;
    };
    let word = type_path(ty)?.get_ident()?;
    word.to_string()
        .starts_with(char::is_lowercase)
        .then_some(word)
}

/// Reads the source attribute of a parameter of type `ty`. Returns `None` after reporting an error.
fn read_source(inert: &Inert, ty: &Type, errors: &mut Errors) -> Option<Source> {
    let attribute = &inert.attribute;
    let function = attribute.path().segments.last()?.ident.clone();
    match inert.name.as_str() {
        name @ ("context" | "ctx" | "request_scoped") => {
            if !matches!(attribute.meta, syn::Meta::Path(_)) {
                let message = format!("`#[{name}]` takes no arguments. Remove them");
                errors.push(attribute, message);
                return None;
            }
            let span = function.span();
            Some(match name {
                "ctx" => Source::MessageContext(span),
                "context" => Source::Context(span),
                _ => Source::RequestScoped(read_scoped(ty, errors)?),
            })
        }
        "custom" => match inert.arguments::<Expr>() {
            Ok(source) => Some(Source::Custom(unbraced(source))),
            Err(_) => {
                let message = "`#[custom]` needs one source: `#[custom(current_user())]`";
                errors.push(attribute, message);
                None
            }
        },
        name => {
            let NameAndPipes { name: key, pipes } = match inert.arguments() {
                Ok(arguments) => arguments,
                Err(error) => {
                    errors.add(error);
                    return None;
                }
            };
            if let (None, Some(word)) = (&key, pipes.first().and_then(bare_word)) {
                let message = format!("the name goes in quotes: `#[{name}(\"{word}\")]`");
                errors.push(word, message);
                return None;
            }
            if key.is_none() && matches!(name, "param" | "header") {
                let example = if name == "param" { "id" } else { "x-role" };
                let message = format!("`#[{name}]` needs a name: `#[{name}(\"{example}\")]`");
                errors.push(attribute, message);
                return None;
            }
            Some(Source::Data {
                function,
                name: key,
                pipes,
            })
        }
    }
}

/// Returns the source of a request-scoped parameter `Arc<T>`, a class that the module creates. Returns `None` after
/// reporting another type.
fn read_scoped(ty: &Type, errors: &mut Errors) -> Option<Enhancer> {
    let is_shared = type_name(ty).is_some_and(|name| name == "Arc");
    if let (true, Some(value)) = (is_shared, first_type_argument(ty)) {
        let source = parse_quote_spanned!(at(value.span())=> ::pravel::RequestScopedArg<#value>);
        return Some(Enhancer::Class(source));
    }
    let value = match ungrouped(ty) {
        Type::Reference(reference) => &reference.elem,
        other => other,
    };
    let shared = suggest_owned(value);
    errors.push(
        ty,
        format!("a request-scoped value is shared: write {shared}"),
    );
    None
}

impl Param {
    /// Returns the classes and instances that the source needs: the pipes in order, or the source of a
    /// request-scoped value.
    pub fn enhancers(&self) -> &[Enhancer] {
        match &self.source {
            Source::Data { pipes, .. } => pipes,
            Source::RequestScoped(source) => std::slice::from_ref(source),
            Source::Context(_) | Source::MessageContext(_) | Source::Custom(_) => &[],
        }
    }

    /// Tells whether the value is part of the request or the message.
    pub fn is_data(&self) -> bool {
        matches!(self.source, Source::Data { .. })
    }

    /// Writes the expression that creates the source, such as `param("id").to::<i64>()`.
    ///
    /// A source that could produce another type than the parameter has gets a variable `name` in `bindings`. The
    /// variable stands at the type of the parameter, so a wrong type is an error there.
    pub fn expand(
        &self,
        name: &Ident,
        classes: &Classes,
        bindings: &mut TokenStream,
    ) -> TokenStream {
        let ty = &self.ty;
        let ty_span = at(ty.span());
        let source = match &self.source {
            Source::Context(span) => quote_spanned!(at(*span)=> ::pravel::context()),
            Source::Custom(source) => source.to_token_stream(),
            Source::RequestScoped(source) => classes.value(source),
            Source::MessageContext(span) => {
                let reader = quote_spanned!(at(*span)=> ::pravel::rpc_context);
                return quote_spanned!(ty_span=> #reader::<#ty>());
            }
            Source::Data {
                function,
                name,
                pipes,
            } => {
                let mut source = expand_reader(function, name.as_ref());
                if pipes.is_empty() {
                    let value = generated("source", ty.span());
                    // Validates a type that is `Validate`. `routes` imports the traits of the method.
                    return quote_spanned! {ty_span=> {
                        let #value = #source.to::<#ty>();
                        (&::pravel::__private::ValidateProbe::of(&#value)).__pravel_validated(#value)
                    }};
                }
                for pipe in pipes {
                    let value = classes.value(pipe);
                    let span = at(pipe.span());
                    source = quote_spanned!(span=> #source.pipe(#value));
                }
                source
            }
        };
        let carried = &self.carried;
        bindings.extend(quote_spanned!(ty_span=> #(#carried)* let #name = #source;));
        quote_spanned!(ty_span=> ::pravel::__private::argument::<#ty, _>(#name))
    }
}

/// Writes the call that reads a part of the request or the message, such as `query("page")` or `query_all()`.
fn expand_reader(function: &Ident, name: Option<&LitStr>) -> TokenStream {
    let span = at(function.span());
    let attribute = function.to_string();
    let builder = match (attribute.as_str(), name) {
        ("query", None) => "query_all",
        ("body", Some(_)) => "body_field",
        ("payload", Some(_)) => "payload_field",
        (other, _) => other,
    };
    let builder = Ident::new(builder, span);
    quote_spanned!(span=> ::pravel::#builder(#name))
}
