//! Guards, interceptors, pipes and filters in attributes, and the calls that find lifecycle hooks.

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, format_ident, quote_spanned};
use syn::{
    Expr, Ident, Path, PathArguments, Token, Type,
    parse::{Parse, ParseStream, discouraged::Speculative},
    spanned::Spanned,
};

use crate::support::{Errors, Names, at, display, type_path, unbraced};

/// Largest number of enhancer classes of a controller, the size of the tuples `pravel-core` supports.
const MAX_CLASSES: usize = 16;

/// One argument of `#[use_guards(..)]` and the like, or one pipe of a parameter.
#[derive(Clone)]
pub enum Enhancer {
    /// A class, which the owning module creates: `RolesGuard`.
    Class(Type),
    /// Any other expression: `RateLimit::new(5)`.
    Instance(Expr),
}

impl Parse for Enhancer {
    /// Reads a class when the argument is a plain type path, and an expression otherwise.
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let ahead = input.fork();
        if let Ok(ty) = ahead.parse::<Type>() {
            let ends = ahead.is_empty() || ahead.peek(Token![,]);
            if ends && type_path(&ty).is_some_and(is_class_path) {
                input.advance_to(&ahead);
                return Ok(Self::Class(ty));
            }
        }
        input.parse().map(unbraced).map(Self::Instance)
    }
}

impl ToTokens for Enhancer {
    /// Writes the argument as the user wrote it.
    fn to_tokens(&self, tokens: &mut TokenStream) {
        match self {
            Self::Class(ty) => ty.to_tokens(tokens),
            Self::Instance(expression) => expression.to_tokens(tokens),
        }
    }
}

/// Tells whether a type path can name a class. `RateLimit::new()` cannot, although it parses as a type.
fn is_class_path(path: &Path) -> bool {
    let mut segments = path.segments.iter();
    !segments.any(|segment| matches!(segment.arguments, PathArguments::Parenthesized(_)))
}

/// The enhancer classes of a controller, each once, with the name of the variable that holds its instance.
pub struct Classes {
    names: Names,
    entries: Vec<(Type, Ident)>,
    /// Whether there are more classes than a controller can use.
    pub has_too_many: bool,
    /// Whether every use of a class names its type, so that the lint attributes at that use decide about it.
    pub are_named_at_use: bool,
}

impl Default for Classes {
    /// Creates an empty list. The names are those of the variables in the generated functions, with one for each of
    /// the eight parameters that a route may have.
    fn default() -> Self {
        Self {
            names: Names::with_reserved(&[
                "builder",
                "module",
                "probe",
                "controller",
                "arg_0",
                "arg_1",
                "arg_2",
                "arg_3",
                "arg_4",
                "arg_5",
                "arg_6",
                "arg_7",
            ]),
            entries: Vec::new(),
            has_too_many: false,
            are_named_at_use: false,
        }
    }
}

impl Classes {
    /// Adds the class of an enhancer, unless it is an instance or already known.
    pub fn add(&mut self, enhancer: &Enhancer, errors: &mut Errors) {
        let Enhancer::Class(ty) = enhancer else {
            return;
        };
        if self.name_of(ty).is_some() {
            return;
        }
        if self.entries.len() == MAX_CLASSES {
            let message = "a controller uses at most 16 enhancer classes. Move some routes to another controller";
            if !self.has_too_many {
                errors.push(ty, message);
            }
            self.has_too_many = true;
            return;
        }
        self.entries.push((ty.clone(), self.names.of_type(ty)));
    }

    /// Returns the classes in the order they were added.
    pub fn types(&self) -> impl Iterator<Item = &Type> {
        self.entries.iter().map(|(ty, _)| ty)
    }

    /// Returns the variables that hold the instances, in the same order as [`Self::types`].
    pub fn variables(&self) -> impl Iterator<Item = Ident> {
        let entries = self.entries.iter();
        entries.map(|(_, name)| name.clone())
    }

    /// Returns the expression that passes an enhancer to a builder.
    pub fn value(&self, enhancer: &Enhancer) -> TokenStream {
        match enhancer {
            Enhancer::Instance(expression) => expression.to_token_stream(),
            Enhancer::Class(ty) => {
                let span = at(ty.span());
                let variable = self.name_of(ty);
                if self.are_named_at_use {
                    quote_spanned!(span=> <::std::sync::Arc<#ty> as ::std::clone::Clone>::clone(&#variable))
                } else {
                    quote_spanned!(span=> ::std::clone::Clone::clone(&#variable))
                }
            }
        }
    }

    /// Returns the variable name of a class.
    fn name_of(&self, ty: &Type) -> Option<&Ident> {
        let wanted = display(ty);
        let mut entries = self.entries.iter();
        let (_, name) = entries.find(|(known, _)| display(known) == wanted)?;
        Some(name)
    }
}

/// The lifecycle hooks and `Discoverable`, as `pravel-core` names them in its detection traits and functions.
const HOOKS: [(&str, &str); 6] = [
    ("OnModuleInit", "on_module_init"),
    ("OnApplicationBootstrap", "on_application_bootstrap"),
    ("OnModuleDestroy", "on_module_destroy"),
    ("BeforeApplicationShutdown", "before_application_shutdown"),
    ("OnApplicationShutdown", "on_application_shutdown"),
    ("Discoverable", "discover"),
];

/// Writes the import of the traits behind [`detect_hooks`]. They stay unnamed, so they cannot hide a user's type.
pub fn import_detection() -> TokenStream {
    let span = at(Span::call_site());
    let detect = HOOKS.map(|(hook, _)| format_ident!("Detect{hook}", span = span));
    let skip = HOOKS.map(|(hook, _)| format_ident!("Skip{hook}", span = span));
    quote_spanned! {span=>
        #[allow(unused_imports)]
        use ::pravel::__private::{#(#detect as _, #skip as _,)*};
    }
}

/// Writes the type of a function that registers something of a module, for a field of the module struct.
pub fn register_type(span: Span) -> TokenStream {
    quote_spanned! {span=>
        ::std::boxed::Box<
            dyn ::std::ops::Fn(&mut ::pravel::ModuleBuilder)
                + ::std::marker::Send
                + ::std::marker::Sync,
        >
    }
}

/// Writes the calls that register the lifecycle hooks `target`, a reference to an `Arc`, turns out to have, and what it
/// offers as a `Discoverable`.
pub fn detect_hooks(target: &TokenStream) -> TokenStream {
    let span = at(target.span());
    let methods = HOOKS.map(|(_, method)| format_ident!("__pravel_detect_{method}", span = span));
    quote_spanned! {span=>
        let __pravel_probe = &::pravel::__private::HookProbe(#target);
        #(__pravel_probe.#methods(__pravel_module);)*
    }
}

#[cfg(test)]
mod tests {
    use quote::quote;
    use syn::punctuated::Punctuated;

    use super::*;

    /// Parses a comma-separated list of enhancers.
    fn parse_list(tokens: TokenStream) -> Vec<Enhancer> {
        let parser = Punctuated::<Enhancer, Token![,]>::parse_terminated;
        let list = syn::parse::Parser::parse2(parser, tokens).unwrap();
        list.into_iter().collect()
    }

    /// V16: a plain type path is a class; calls, literals with braces and blocks are instances.
    #[test]
    fn class_or_instance() {
        for (tokens, is_class) in [
            (quote!(A), true),
            (quote!(a::B<C>), true),
            (quote!(::a::B<C, 5>), true),
            (quote!(A::new()), false),
            (quote!(A::new(x)), false),
            (quote!(A::new(5)), false),
            (quote!(A::<B>::new()), false),
            (quote!(DeserializePipe::<Dto>::new()), false),
            (quote!(A {}), false),
            (quote!(A { strict: true }), false),
            (quote!({ A }), false),
            (quote!(a::<B>(1).c), false),
            (quote!(&A), false),
            (quote!(A.b()), false),
        ] {
            let list = parse_list(quote!(#tokens, #tokens));
            assert_eq!(list.len(), 2, "{tokens}");
            for enhancer in list {
                assert_eq!(matches!(enhancer, Enhancer::Class(_)), is_class, "{tokens}");
            }
        }
    }

    /// A class used twice is created once; the same name with other arguments is another class.
    #[test]
    fn classes_are_listed_once() {
        let mut classes = Classes::default();
        let mut errors = Errors::default();
        for enhancer in parse_list(quote!(A, B<C>, A, B<D>, E::new())) {
            classes.add(&enhancer, &mut errors);
        }
        assert!(errors.is_empty());
        let names: Vec<_> = classes.variables().map(|name| name.to_string()).collect();
        assert_eq!(names, ["__pravel_a", "__pravel_b", "__pravel_b_2"]);
        assert_eq!(
            classes.types().map(display).collect::<Vec<_>>(),
            ["A", "B<C>", "B<D>"]
        );
    }
}
