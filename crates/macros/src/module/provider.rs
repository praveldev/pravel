//! Reads the entries of `providers`.

use proc_macro2::{Span, TokenStream};
use quote::ToTokens;
use syn::{Expr, Ident, Token, Type, braced, bracketed, ext::IdentExt, parse::ParseStream};

use super::parse::{parse_type, parse_types, reject_attributes};
use crate::support::{Errors, type_name, unbraced};

/// Largest number of factory parameters, the size of the tuples `pravel-core` supports.
const MAX_INJECTED: usize = 16;

/// What every custom provider needs, for error messages.
const NEEDS: &str = "a custom provider needs `provide` and exactly one of \
                     `use_class`, `use_value`, `use_factory`, `use_existing`";

/// One entry of `providers`.
pub struct Provider {
    pub token: Token,
    pub recipe: Recipe,
}

/// What a provider is found under.
pub enum Token {
    /// A type, which consumers take as `Arc<T>`.
    Type(Box<Type>),
    /// `APP_GUARD` and the like, at the place where it is written.
    App(Component, Span),
}

/// The global components.
#[derive(Clone, Copy)]
pub enum Component {
    /// `APP_GUARD`.
    Guard,
    /// `APP_INTERCEPTOR`.
    Interceptor,
    /// `APP_PIPE`.
    Pipe,
    /// `APP_FILTER`.
    Filter,
}

/// How a provider is created.
pub enum Recipe {
    /// By its constructor.
    Class(Type),
    /// From an expression.
    Value(Expr),
    /// By a function, which receives the listed providers.
    Factory {
        /// The function or closure.
        function: Expr,
        /// Types of the providers it receives.
        inject: Vec<Type>,
    },
    /// Not at all: it is another name of this provider.
    Existing(Type),
}

impl Component {
    /// Recognises a component by the name of its token, also as a path such as `pravel::APP_GUARD`.
    fn from_token(token: &Type) -> Option<Self> {
        let name = type_name(token)?.to_string();
        Some(match name.as_str() {
            "APP_GUARD" => Self::Guard,
            "APP_INTERCEPTOR" => Self::Interceptor,
            "APP_PIPE" => Self::Pipe,
            "APP_FILTER" => Self::Filter,
            _ => return None,
        })
    }

    /// Returns the name of the function of `ModuleBuilder` that registers it.
    pub fn function(self) -> &'static str {
        match self {
            Self::Guard => "app_guard",
            Self::Interceptor => "app_interceptor",
            Self::Pipe => "app_pipe",
            Self::Filter => "app_filter",
        }
    }
}

/// The keys of a custom provider as they are read.
#[derive(Default)]
struct Draft {
    provide: Option<Type>,
    recipes: Vec<(Ident, Recipe)>,
    inject: Option<(Ident, Vec<Type>)>,
    has_errors: bool,
}

/// Reads the list. Invalid entries are reported and left out.
pub fn parse_providers(input: ParseStream, errors: &mut Errors) -> syn::Result<Vec<Provider>> {
    let mut providers = Vec::new();
    while !input.is_empty() {
        reject_attributes(input, errors)?;
        if input.peek(syn::token::Brace) {
            let entry = input.fork().parse::<proc_macro2::Group>()?;
            let content;
            braced!(content in input);
            let mut draft = Draft::default();
            if let Err(error) = draft.parse(&content, errors) {
                errors.add(error);
                draft.has_errors = true;
                content.parse::<TokenStream>()?;
            }
            providers.extend(draft.finish(&entry, errors));
        } else {
            match parse_type(input) {
                Ok(ty) => providers.push(Provider {
                    token: Token::Type(Box::new(ty.clone())),
                    recipe: Recipe::Class(ty),
                }),
                Err(error) => {
                    errors.add(error);
                    input.parse::<TokenStream>()?;
                    break;
                }
            }
        }
        if !input.is_empty() {
            input.parse::<syn::Token![,]>()?;
        }
    }
    Ok(providers)
}

impl Draft {
    /// Reads `key: value` pairs. Fails when a value cannot be read.
    fn parse(&mut self, input: ParseStream, errors: &mut Errors) -> syn::Result<()> {
        while !input.is_empty() {
            reject_attributes(input, errors)?;
            let key = input.call(Ident::parse_any)?;
            input.parse::<Token![:]>()?;
            let is_repeated = match key.to_string().as_str() {
                "provide" => self.provide.replace(parse_type(input)?).is_some(),
                "use_class" => self.add(&key, Recipe::Class(parse_type(input)?)),
                "use_existing" => self.add(&key, Recipe::Existing(parse_type(input)?)),
                "use_value" => self.add(&key, Recipe::Value(input.parse().map(unbraced)?)),
                "use_factory" => {
                    let recipe = Recipe::Factory {
                        function: input.parse().map(unbraced)?,
                        inject: Vec::new(),
                    };
                    self.add(&key, recipe)
                }
                "inject" => {
                    let content;
                    bracketed!(content in input);
                    let types = parse_types(&content, errors)?;
                    self.inject.replace((key.clone(), types)).is_some()
                }
                _ => {
                    errors.push(&key, format!("unknown key `{key}`: {NEEDS}"));
                    self.has_errors = true;
                    // The value has no known form, so the rest of the entry cannot be read.
                    input.parse::<TokenStream>()?;
                    return Ok(());
                }
            };
            if is_repeated {
                errors.push(&key, format!("`{key}` is given twice. Remove one"));
                self.has_errors = true;
            }
            if !input.is_empty() {
                input.parse::<Token![,]>()?;
            }
        }
        Ok(())
    }

    /// Stores a recipe. Tells whether the same key was already given.
    fn add(&mut self, key: &Ident, recipe: Recipe) -> bool {
        let is_repeated = self.recipes.iter().any(|(known, _)| known == key);
        if !is_repeated {
            self.recipes.push((key.clone(), recipe));
        }
        is_repeated
    }

    /// Checks the combination of keys. Returns `None` after reporting an error.
    fn finish(self, entry: &proc_macro2::Group, errors: &mut Errors) -> Option<Provider> {
        if self.has_errors {
            return None;
        }
        let mut recipes = self.recipes.into_iter();
        let (Some(provide), Some((key, mut recipe))) = (self.provide, recipes.next()) else {
            errors.push(entry, NEEDS);
            return None;
        };
        if let Some((second, _)) = recipes.next() {
            errors.push(second, NEEDS);
            return None;
        }
        if let Some((inject_key, types)) = self.inject {
            let Recipe::Factory { inject, .. } = &mut recipe else {
                errors.push(inject_key, "`inject` belongs to `use_factory`. Remove it");
                return None;
            };
            if let Some(extra) = types.get(MAX_INJECTED) {
                errors.push(extra, "a factory takes at most 16 providers");
                return None;
            }
            *inject = types;
        }
        let token = match Component::from_token(&provide) {
            Some(component) => Token::App(component, syn::spanned::Spanned::span(&provide)),
            None => Token::Type(Box::new(provide.clone())),
        };
        if let (Token::App(..), Recipe::Factory { .. }) = (&token, &recipe) {
            let name = provide.to_token_stream();
            errors.push(
                key,
                format!(
                    "`{name}` cannot use a factory. Declare the provider with `use_factory`, \
                     then write `{{ provide: {name}, use_existing: .. }}`"
                ),
            );
            return None;
        }
        Some(Provider { token, recipe })
    }
}
