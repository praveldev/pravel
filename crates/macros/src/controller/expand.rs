//! Writes `impl Controller`.

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, quote, quote_spanned};
use syn::{Generics, Ident, Type, spanned::Spanned};

use super::{
    ControllerInput,
    attributes::{Decoration, Decorations, Metadata},
    params::Param,
    parse::{Route, Trigger},
    version::Version,
};
use crate::{
    enhancer::{Classes, detect_hooks, import_detection},
    support::{Errors, at, contains_word, display, generated, tuple},
};

impl ControllerInput {
    /// Lists the enhancer classes: the controller's own first, then those of each method and its parameters.
    pub(super) fn classes(&self, errors: &mut Errors) -> Classes {
        let mut classes = Classes::default();
        for enhancer in self.decorations.enhancers() {
            classes.add(enhancer, errors);
        }
        for route in &self.routes {
            let of_params = route.params.iter().flat_map(|param| param.enhancers());
            for enhancer in route.decorations.enhancers().chain(of_params) {
                classes.add(enhancer, errors);
            }
        }
        classes.are_named_at_use = self.routes.iter().any(Route::has_attributes);
        classes
    }

    /// Writes `impl Controller`.
    pub(super) fn expand(&self, classes: &Classes) -> TokenStream {
        let span = at(self.self_ty.span());
        let self_ty = &self.self_ty;
        let (parameters, _, conditions) = self.generics.split_for_impl();
        let types = classes
            .types()
            .map(|ty| quote_spanned!(at(ty.span())=> ::std::sync::Arc<#ty>));
        let injectables = tuple(types, span);
        let pattern = tuple(classes.variables(), span);

        let allow_deprecated = classes.are_named_at_use.then(|| {
            // The list cannot follow the attributes of each route. Every use in `routes` names the class again, there
            // under the attributes of its own route or parameter.
            quote_spanned!(span=> #[allow(deprecated)])
        });
        let has_carried = |route: &Route| !route.carried.is_empty();
        let allow = self.routes.iter().any(has_carried).then(|| {
            // A route left out by `#[cfg]` leaves its enhancers unused.
            quote_spanned!(span=> #[allow(unused_variables, clippy::let_and_return)])
        });
        let import = (!self.routes.is_empty()).then(|| {
            quote_spanned! {span=>
                #[allow(unused_imports)]
                use ::pravel::__private::{
                    DetectDescription as _, DetectValidate as _, PlainReturn as _,
                    PlainReturnType as _, SkipDescription as _, SkipValidate as _,
                };
            }
        });
        let body = self.expand_body(classes, span);
        let configure = expand_configure(classes, &pattern, span);
        quote_spanned! {span=>
            #[automatically_derived]
            impl #parameters ::pravel::Controller for #self_ty #conditions {
                #allow_deprecated
                type Injectables = #injectables;

                /// Describes the routes declared by the attributes.
                #allow
                fn routes(#pattern: Self::Injectables) -> ::pravel::ControllerBuilder<Self> {
                    #import
                    #body
                }

                #configure
            }
        }
    }

    /// Writes the statements that build the controller. Every step is a `let`, except the last one.
    fn expand_body(&self, classes: &Classes, span: Span) -> TokenStream {
        let path = match &self.path {
            Some(path) => quote!(#path),
            None => quote_spanned!(span=> ""),
        };
        let version = self.version.as_ref().map(Version::expand);
        let decorations = expand_decorations(&self.decorations, classes);
        let mut statements = TokenStream::new();
        // The builder call that is not bound to a variable yet.
        let mut last = Some(
            quote_spanned!(span=> ::pravel::ControllerBuilder::new(#path) #version #decorations),
        );
        for route in &self.routes {
            let last_step = last.take().into_iter();
            statements.extend(quote_spanned!(span=> #(let __pravel_builder = #last_step;)*));
            let attributes = &route.carried;
            let route = route.expand(classes);
            let step = quote_spanned!(span=> __pravel_builder.route(#route));
            if attributes.is_empty() {
                last = Some(step);
            } else {
                statements
                    .extend(quote_spanned!(span=> #(#attributes)* let __pravel_builder = #step;));
            }
        }
        let value = last.unwrap_or_else(|| quote_spanned!(span=> __pravel_builder));
        quote!(#statements #value)
    }
}

/// Writes a controller without routes, for one that uses too many enhancer classes.
pub fn stand_in(generics: &Generics, self_ty: &Type) -> TokenStream {
    let span = at(self_ty.span());
    let (parameters, _, conditions) = generics.split_for_impl();
    quote_spanned! {span=>
        #[automatically_derived]
        impl #parameters ::pravel::Controller for #self_ty #conditions {
            type Injectables = ();

            /// Stands in for a controller that has errors.
            fn routes((): Self::Injectables) -> ::pravel::ControllerBuilder<Self> {
                ::pravel::ControllerBuilder::new("")
            }
        }
    }
}

/// Writes the function that registers the lifecycle hooks of the enhancer classes, or nothing without classes.
fn expand_configure(classes: &Classes, pattern: &TokenStream, span: Span) -> Option<TokenStream> {
    // The source of a request-scoped value has no hooks. Looking for them would only repeat the errors about its type.
    let is_scoped = |ty: &Type| display(ty).starts_with("::pravel::RequestScopedArg<");
    let entries = classes.types().zip(classes.variables());
    let mut names = entries.filter(|(ty, _)| !is_scoped(ty)).peekable();
    names.peek()?;
    let import = import_detection();
    let hooks = names.map(|(_, name)| detect_hooks(&quote!(#name)));
    Some(quote_spanned! {span=>
        /// Registers the hooks found on the enhancers.
        fn configure(#pattern: &Self::Injectables, __pravel_module: &mut ::pravel::ModuleBuilder) {
            #import
            #(#hooks)*
        }
    })
}

/// Writes the builder calls for enhancers and metadata, such as `.use_guards(..).set_metadata(..)`.
///
/// The bottom attribute comes first, as TypeScript applies decorators. The enhancers of one attribute keep their order.
fn expand_decorations(decorations: &Decorations, classes: &Classes) -> TokenStream {
    let mut calls = TokenStream::new();
    for one in decorations.0.iter().rev() {
        match one {
            Decoration::Use {
                function,
                enhancers,
            } => {
                let function = Ident::new(&function.to_string(), at(function.span()));
                for enhancer in enhancers {
                    let span = at(enhancer.span());
                    let value = classes.value(enhancer);
                    calls.extend(quote_spanned!(span=> .#function(#value)));
                }
            }
            Decoration::Metadata(Metadata { key, value }) => {
                let span = at(key.span());
                calls.extend(quote_spanned!(span=> .set_metadata(&#key, #value)));
            }
            Decoration::Apply(decorators) => {
                let span = at(decorators.span());
                calls.extend(quote_spanned!(span=> .apply(#decorators)));
            }
        }
    }
    calls
}

impl Trigger {
    /// Writes the calls that start the route and name it, such as `RouteBuilder::get("path").name("find_all")`.
    fn expand(&self, name: &str, span: Span) -> TokenStream {
        match self {
            Self::Http { method, path } => {
                let method = Ident::new(&method.to_string(), at(method.span()));
                let path = match path {
                    Some(path) => quote!(#path),
                    None => quote_spanned!(span=> ""),
                };
                quote_spanned!(span=> ::pravel::RouteBuilder::#method(#path).name(#name))
            }
            Self::Message { function, pattern } => {
                let start = at(function.span());
                let function = Ident::new(&function.to_string(), start);
                let start = quote_spanned!(start=> ::pravel::#function(#pattern));
                quote_spanned!(span=> #start.name(#name))
            }
            Self::Built(route) => {
                // As an argument, a value of another type is an error at the expression.
                quote_spanned!(at(route.span())=> <::pravel::RouteBuilder<(), _>>::name(#route, #name))
            }
        }
    }
}

impl Route {
    /// Tells whether the method or one of its parameters has attributes that generated code needs too.
    fn has_attributes(&self) -> bool {
        !self.carried.is_empty() || self.params.iter().any(|param| !param.carried.is_empty())
    }

    /// Writes the expression that builds the route.
    fn expand(&self, classes: &Classes) -> TokenStream {
        let span = at(self.name.span());
        let name = syn::ext::IdentExt::unraw(&self.name).to_string();
        let start = self.trigger.expand(&name, span);
        let decorations = expand_decorations(&self.decorations, classes);
        let http_code = self.http_code.as_ref();
        let http_code =
            http_code.map(|status| quote_spanned!(at(status.span())=> .http_code(#status)));
        let version = self.version.as_ref().map(Version::expand);
        let params = (!self.params.is_empty()).then(|| {
            let mut bindings = TokenStream::new();
            let params = self.params.iter().zip(self.argument_names());
            let sources: Vec<_> = params
                .map(|(param, name)| param.expand(&name, classes, &mut bindings))
                .collect();
            let sources = tuple(sources, span);
            if bindings.is_empty() {
                quote_spanned!(span=> .params(#sources))
            } else {
                quote_spanned!(span=> .params({ #bindings #sources }))
            }
        });
        let description = self.expand_description(span);
        let handler = self.expand_handler();
        quote_spanned! {span=>
            #start
                #decorations
                #http_code
                #version
                #description
                #params
                .handler(#handler)
        }
    }

    /// Writes the calls that document an HTTP route: `.comment(..)` with its `///`, and `.types(..)` for each type that it
    /// reads from the request or returns, which is empty unless another crate describes the type.
    fn expand_description(&self, span: Span) -> Option<TokenStream> {
        if matches!(self.trigger, Trigger::Message { .. }) {
            return None;
        }
        let comment = self.comment.iter();
        let read = self.params.iter().filter(|param| param.is_data());
        let read = read.map(|Param { ty, .. }| {
            quote_spanned! {at(ty.span())=>
                .types((&::pravel::__private::TypeProbe::<#ty>::new()).__pravel_described())
            }
        });
        // An expression cannot name `impl Trait`.
        let output = Some(&self.output).filter(|ty| !contains_word(ty.to_token_stream(), "impl"));
        let returned = output.map(|ty| {
            quote_spanned! {at(ty.span())=>
                .types(
                    (&::pravel::__private::ReturnProbe::<#ty>::new().__pravel_value())
                        .__pravel_described()
                )
            }
        });
        Some(quote_spanned!(span=> #(.comment(#comment))* #(#read)* #returned))
    }

    /// Returns one variable name per parameter: `__pravel_arg_0` and so on.
    fn argument_names(&self) -> Vec<Ident> {
        let params = self.params.iter().enumerate();
        params
            .map(|(index, param)| generated(format_args!("arg_{index}"), param.ty.span()))
            .collect()
    }

    /// Writes the closure that calls the method.
    ///
    /// It names the method as `Self::find_one`: `controller.clone()` would clone the `Arc` when a route is called `clone`.
    fn expand_handler(&self) -> TokenStream {
        let span = at(self.name.span());
        let output = at(self.output.span());
        let types: Vec<_> = self.params.iter().map(|param| &param.ty).collect();
        let arguments = self.argument_names();
        let name = &self.name;
        let receiver = if self.by_reference {
            quote_spanned!(span=> &__pravel_controller)
        } else {
            quote_spanned!(span=> __pravel_controller)
        };
        let mut call = quote_spanned!(span=> Self::#name(#receiver #(, #arguments)*));
        if self.is_async {
            call = quote_spanned!(span=> #call.await);
        }
        quote_spanned! {output=>
            |__pravel_controller: ::std::sync::Arc<Self> #(, #arguments: #types)*| async move {
                ::pravel::__private::Returned(#call).__pravel_into_result()
            }
        }
    }
}
