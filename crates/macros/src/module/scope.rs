//! Writes the scope of a module: the type through which its providers find each other.

use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote, quote_spanned};
use syn::{Expr, Generics, Ident, Type, TypeParamBound, ext::IdentExt, spanned::Spanned};

use super::{
    generics::{marker, marker_value, to_extend},
    global::Globals,
    provider::{Provider, Recipe, Token},
};
use crate::{
    enhancer::{detect_hooks, import_detection, register_type},
    support::{Names, at, contains_word, display, generated, tuple, ungrouped},
};

/// A provider with a type as its token, and the name of its cell, method and variable.
pub struct Slot<'a> {
    pub token: &'a Type,
    pub recipe: &'a Recipe,
    pub name: Ident,
    /// Position of the entry in `providers`.
    pub position: usize,
    /// For a value provided as a trait: the variable with the function that registers the hooks of its own type.
    pub register: Option<Ident>,
    /// For a class behind another token: the class, and the name under which its instance is kept for the hooks.
    pub class: Option<(&'a Type, Ident)>,
}

/// An imported module, and the name under which the scope keeps it.
struct ImportedModule<'a> {
    ty: &'a Type,
    name: Ident,
}

/// The scope of a module.
pub struct Scope<'a> {
    pub name: Ident,
    module: &'a Ident,
    /// Parameters of the module, which the scope has too.
    generics: &'a Generics,
    imports: Vec<ImportedModule<'a>>,
    pub slots: Vec<Slot<'a>>,
    pub globals: Globals,
}

impl<'a> Scope<'a> {
    /// Gives every provider a name. `APP_*` entries have no place in the scope.
    pub fn new(
        module: &'a Ident,
        generics: &'a Generics,
        imports: &'a [Type],
        providers: &'a [Provider],
        globals: Globals,
        names: &mut Names,
    ) -> Self {
        let import = |(index, ty): (usize, &'a Type)| ImportedModule {
            ty,
            name: names.unique(&format!("import_{index}"), ty.span()),
        };
        let imports = imports.iter().enumerate().map(import).collect();
        let mut slots = Vec::new();
        for (position, provider) in providers.iter().enumerate() {
            let Token::Type(token) = &provider.token else {
                continue;
            };
            let named_after = match &provider.recipe {
                Recipe::Class(class) => class,
                _ => token,
            };
            let name = names.of_type(named_after);
            let has_own_type =
                matches!(provider.recipe, Recipe::Value(_)) && is_hookable_trait(token);
            let register = has_own_type.then(|| names.with_suffix(&name, "register"));
            let class = match &provider.recipe {
                Recipe::Class(class) if display(class) != display(token) => {
                    Some((class, names.with_suffix(&name, "class")))
                }
                _ => None,
            };
            slots.push(Slot {
                token,
                recipe: &provider.recipe,
                name,
                position,
                register,
                class,
            });
        }
        Self {
            name: format_ident!("__Pravel{}Scope", module.unraw(), span = at(module.span())),
            module,
            generics,
            imports,
            slots,
            globals,
        }
    }

    /// Writes the struct and its implementations.
    pub fn expand(&self) -> TokenStream {
        let span = at(self.module.span());
        let (name, module) = (&self.name, self.module);
        let doc = format!("Providers visible inside `{module}` while it is created.");
        let import_fields = self.import_names();
        let imports = self.imports.iter().map(|import| import.ty);
        let fields = self.slots.iter().map(Slot::scope_fields);
        let import_impls = self.imports.iter().enumerate();
        let import_impls = import_impls.map(|(index, import)| self.expand_import(index, import));
        let globals = (self.globals == Globals::Reads).then(|| self.expand_globals(span));
        let slots = self.slots.iter().map(|slot| self.expand_slot(slot));
        let (parameters, _, conditions) = self.generics.split_for_impl();
        let marker = marker(self.generics, self.module.span());
        let marker = marker.map(|(name, ty)| quote_spanned!(span=> #name: #ty,));
        quote_spanned! {span=>
            #[doc = #doc]
            #[doc(hidden)]
            struct #name #parameters #conditions {
                #(#import_fields: ::std::sync::Arc<#imports>,)*
                #(#fields)*
                #marker
            }

            #(#import_impls)*
            #globals
            #(#slots)*
        }
    }

    /// Returns the names under which the imported modules are kept: `__pravel_import_0` and so on.
    pub fn import_names(&self) -> impl Iterator<Item = &Ident> {
        self.imports.iter().map(|import| &import.name)
    }

    /// Writes the statements that create the scope: the values first, in declaration order.
    pub fn expand_creation(&self) -> TokenStream {
        let span = at(self.module.span());
        let name = &self.name;
        let (_, arguments, _) = self.generics.split_for_impl();
        let arguments = arguments.as_turbofish();
        let marker = marker_value(self.generics, self.module.span());
        let imports = self.import_names();
        let mut values = TokenStream::new();
        let mut fields = TokenStream::new();
        for slot in &self.slots {
            let (field, token) = (&slot.name, slot.token);
            let slot_span = at(token.span());
            match slot.recipe {
                Recipe::Value(value) => {
                    values.extend(slot.expand_value(value));
                    fields.extend(quote_spanned!(slot_span=> #field,));
                }
                Recipe::Class(_) | Recipe::Factory { .. } | Recipe::Existing(_) => {
                    let cell = quote_spanned!(slot_span=> #field: ::pravel::ProviderCell::new(),);
                    fields.extend(cell);
                }
            }
            if let Some((_, name)) = &slot.class {
                let empty = quote_spanned!(slot_span=> #name: ::std::sync::OnceLock::new(),);
                fields.extend(empty);
            }
        }
        quote_spanned! {span=>
            #values
            let __pravel_scope = #name #arguments { #(#imports,)* #fields #marker };
        }
    }

    /// Writes the expression that resolves `ty`. Errors about it point at `ty`.
    pub fn resolve(&self, ty: &Type) -> TokenStream {
        let span = at(ty.span());
        let scope = self.type_at(span);
        quote_spanned!(span=> <#scope as ::pravel::Resolve<#ty, _>>::resolve(&__pravel_scope).await?)
    }

    /// Writes the expression that returns an own provider, creating it on first use.
    pub fn call(&self, method: &Ident) -> TokenStream {
        let span = method.span();
        let name = self.name_at(span);
        // A path, because a user's trait for every type could have a method with the same receiver.
        quote_spanned!(span=> #name::#method(&__pravel_scope).await?)
    }

    /// Writes the statements that create the aliases, so that a test can replace one that nobody uses. They come after
    /// the other providers: an alias must not create its target earlier than its place in the list says.
    pub fn expand_aliases(&self) -> TokenStream {
        let aliases = self.slots.iter();
        let aliases = aliases.filter(|slot| matches!(slot.recipe, Recipe::Existing(_)));
        let aliases = aliases.map(|slot| {
            let call = self.call(&slot.name);
            quote_spanned!(slot.name.span()=> let _ = #call;)
        });
        aliases.collect()
    }

    /// Writes the constant that holds the depth of an own provider.
    pub fn depth(&self, token: &Type) -> TokenStream {
        let span = at(token.span());
        let scope = self.type_at(span);
        quote_spanned!(span=> <#scope as ::pravel::Resolve<#token, ::pravel::Own>>::DEPTH)
    }

    /// Returns the name of the scope at another place, so that errors point there.
    fn name_at(&self, span: Span) -> Ident {
        let mut name = self.name.clone();
        name.set_span(span);
        name
    }

    /// Returns the type of the scope, with the parameters of the module, at another place.
    pub fn type_at(&self, span: Span) -> TokenStream {
        let name = self.name_at(span);
        let (_, arguments, _) = self.generics.split_for_impl();
        quote!(#name #arguments)
    }

    /// Makes everything an imported module exports visible in the scope. A global module also sees what an imported
    /// global module exports.
    fn expand_import(&self, index: usize, import: &ImportedModule) -> TokenStream {
        let (ty, field) = (import.ty, &import.name);
        let span = at(ty.span());
        let exported = |owner: TokenStream| {
            quote_spanned! {span=>
                ::std::future::ready(::std::result::Result::Ok(#owner::export(&self.#field)))
            }
        };
        let doc = format!("Returns the provider exported by `{}`.", display(ty));
        let depth = quote_spanned!(span=> 0);
        let import = self.expand_source(
            quote_spanned!(span=> ::pravel::Import<#index>),
            quote_spanned!(span=> #ty: ::pravel::Export<__PravelT>),
            [
                &depth,
                &exported(quote_spanned!(span=> <#ty as ::pravel::Export<__PravelT>>)),
            ],
            (span, &doc),
        );
        let global = (self.globals == Globals::Is).then(|| {
            self.expand_source(
                quote_spanned!(span=> ::pravel::ImportGlobal<#index, __PravelK>),
                quote_spanned!(span=> __PravelT: ::pravel::Global<__PravelK, Module = #ty>),
                [
                    &depth,
                    &exported(quote_spanned!(span=> <__PravelT as ::pravel::Global<__PravelK>>)),
                ],
                (span, &doc),
            )
        });
        quote!(#import #global)
    }

    /// Makes everything that global modules export visible in the scope.
    fn expand_globals(&self, span: Span) -> TokenStream {
        let depth = quote_spanned! {span=>
            {
                let __pravel_cycle =
                    <<__PravelT as ::pravel::Global<__PravelK>>::Module as ::pravel::ModuleDepth>::DEPTH;
                0
            }
        };
        self.expand_source(
            quote_spanned!(span=> ::pravel::ViaGlobal<__PravelK>),
            quote_spanned!(span=> __PravelT: ::pravel::Global<__PravelK>),
            [
                &depth,
                &quote_spanned!(span=> ::pravel::global::<__PravelT, __PravelK>()),
            ],
            (
                span,
                "Returns the provider of a global module. Fails when that cannot be created.",
            ),
        )
    }

    /// Writes `Resolve` for every type for which `condition` holds, with its depth and the future that returns it. The
    /// parameter `__PravelK` is there when `source` names it.
    fn expand_source(
        &self,
        source: TokenStream,
        condition: TokenStream,
        [depth, future]: [&TokenStream; 2],
        (span, doc): (Span, &str),
    ) -> TokenStream {
        let scope = self.type_at(self.name.span());
        let (parameters, conditions) = to_extend(self.generics);
        let has_key = contains_word(source.clone(), "__PravelK");
        let key = has_key.then(|| quote_spanned!(span=> __PravelK: 'static,));
        let hidden = has_key.then(|| quote_spanned!(span=> #[diagnostic::do_not_recommend]));
        quote_spanned! {span=>
            #hidden
            impl<__PravelT: ?::std::marker::Sized + ::std::marker::Send + ::std::marker::Sync + 'static, #key #parameters>
                ::pravel::Resolve<__PravelT, #source> for #scope
            where
                #condition,
                #conditions
            {
                const DEPTH: ::std::primitive::usize = #depth;

                #[doc = #doc]
                fn resolve(&self) -> ::pravel::BoxFuture<'_, ::pravel::Result<::std::sync::Arc<__PravelT>>> {
                    ::std::boxed::Box::pin(#future)
                }
            }
        }
    }

    /// Writes the method that creates a provider and its `Resolve` implementation.
    fn expand_slot(&self, slot: &Slot) -> TokenStream {
        let token = slot.token;
        let scope = self.type_at(self.name.span());
        let (parameters, _, conditions) = self.generics.split_for_impl();
        let span = at(token.span());
        let method = slot.expand_method();
        let method = method
            .map(|method| quote_spanned!(span=> impl #parameters #scope #conditions { #method }));
        let depth = slot.expand_depth();
        let doc = format!("Returns the shared `{}`.{}", display(token), slot.failure());
        let body = slot.expand_resolve();
        quote_spanned! {span=>
            #method

            impl #parameters ::pravel::Resolve<#token, ::pravel::Own> for #scope #conditions {
                const DEPTH: ::std::primitive::usize = #depth;

                #[doc = #doc]
                fn resolve(&self) -> ::pravel::BoxFuture<'_, ::pravel::Result<::std::sync::Arc<#token>>> {
                    #body
                }
            }
        }
    }
}

impl Slot<'_> {
    /// Says when resolving fails, for the generated descriptions.
    fn failure(&self) -> &'static str {
        match self.recipe {
            Recipe::Class(_) => " Fails when its constructor fails.",
            Recipe::Value(_) => " Never fails.",
            Recipe::Factory { .. } => " Fails when its factory fails.",
            Recipe::Existing(_) => " Fails when the provider it stands for fails.",
        }
    }

    /// Writes the fields of the scope struct: the value or its cell, and the place for a class behind another token.
    fn scope_fields(&self) -> TokenStream {
        let (name, token) = (&self.name, self.token);
        let span = at(token.span());
        let class = self.class.as_ref().map(|(class, name)| {
            quote_spanned!(at(class.span())=> #name: ::std::sync::OnceLock<::std::sync::Arc<#class>>,)
        });
        match self.recipe {
            Recipe::Value(_) => quote_spanned!(span=> #name: ::std::sync::Arc<#token>,),
            _ => quote_spanned!(span=> #name: ::pravel::ProviderCell<#token>, #class),
        }
    }

    /// Writes the method that creates the provider on first use. Values need none.
    fn expand_method(&self) -> Option<TokenStream> {
        let (name, token) = (&self.name, self.token);
        let span = at(name.span());
        let create = match self.recipe {
            Recipe::Class(class) => self.expand_class(class),
            Recipe::Factory { function, inject } => self.expand_factory(function, inject),
            Recipe::Existing(target) => {
                let span = at(target.span());
                let shared = self.expand_shared(span);
                quote_spanned! {span=>
                    let __pravel_instance = <Self as ::pravel::Resolve<#target, _>>::resolve(self).await?;
                    #shared
                }
            }
            Recipe::Value(_) => return None,
        };
        let shown = display(token);
        let failure = self.failure();
        let doc = format!("Returns the shared `{shown}`, creating it on first use.{failure}");
        Some(quote_spanned! {span=>
            #[doc = #doc]
            async fn #name(&self) -> ::pravel::Result<::std::sync::Arc<#token>> {
                let __pravel_create = async { #create };
                ::pravel::ProviderCell::get_or_init(&self.#name, __pravel_create).await
            }
        })
    }

    /// Writes the statements that convert `__pravel_instance` to the token and return it. The conversion is a statement
    /// of its own, for a clear error at `span` when the instance does not have the type of the token.
    fn expand_shared(&self, span: Span) -> TokenStream {
        let token = self.token;
        quote_spanned! {span=>
            let __pravel_shared: ::std::sync::Arc<#token> = __pravel_instance;
            ::std::result::Result::Ok(__pravel_shared)
        }
    }

    /// Writes the call of a constructor. Behind another token, the instance is kept for its hooks too.
    fn expand_class(&self, class: &Type) -> TokenStream {
        let span = at(class.span());
        // The type is on the variable: as an argument of `inject` it doubles every error.
        let instance = quote_spanned! {span=>
            let __pravel_instance: #class = ::pravel::inject(self).await?;
        };
        let Some((_, kept)) = &self.class else {
            return quote_spanned! {span=>
                #instance
                ::std::result::Result::Ok(::std::sync::Arc::new(__pravel_instance))
            };
        };
        let shared = self.expand_shared(span);
        quote_spanned! {span=>
            #instance
            let __pravel_instance = ::std::sync::Arc::new(__pravel_instance);
            let _ = ::std::sync::OnceLock::set(&self.#kept, ::std::clone::Clone::clone(&__pravel_instance));
            #shared
        }
    }

    /// Writes the statements that evaluate a value and share it.
    ///
    /// The hooks of a value provided as a trait are found before the conversion to the trait, which hides its type.
    /// Their function stays `None` when a test replaces the value.
    fn expand_value(&self, value: &Expr) -> TokenStream {
        let (name, token) = (&self.name, self.token);
        let span = at(token.span());
        let mut declaration = None;
        let create = if let Some(register) = &self.register {
            let ty = register_type(span);
            declaration = Some(quote_spanned! {span=>
                let mut #register: ::std::option::Option<#ty> = ::std::option::Option::None;
            });
            let import = import_detection();
            let hooks = detect_hooks(&quote_spanned!(span=> &__pravel_instance));
            let shared = self.expand_shared(span);
            quote_spanned! {span=>
                let __pravel_instance = ::std::sync::Arc::new(#value);
                #register = {
                    #import
                    let __pravel_instance = ::std::clone::Clone::clone(&__pravel_instance);
                    ::std::option::Option::Some(::std::boxed::Box::new(
                        move |__pravel_module: &mut ::pravel::ModuleBuilder| { #hooks }
                    ))
                };
                #shared
            }
        } else {
            quote_spanned! {span=>
                let __pravel_value: ::std::sync::Arc<#token> = ::std::sync::Arc::new(#value);
                ::std::result::Result::Ok(__pravel_value)
            }
        };
        // At the value, because it decides whether the block is `Send`.
        let create = quote_spanned!(at(value.span())=> let __pravel_create = async { #create };);
        quote_spanned! {span=>
            #declaration
            #create
            let #name: ::std::sync::Arc<#token> =
                ::pravel::ProviderCell::get_or_init(&::pravel::ProviderCell::new(), __pravel_create).await?;
        }
    }

    /// Writes the call of a factory with the providers it asks for.
    fn expand_factory(&self, function: &syn::Expr, inject: &[Type]) -> TokenStream {
        let span = at(function.span());
        let token = self.token;
        let names: Vec<_> = inject
            .iter()
            .enumerate()
            .map(|(index, ty)| generated(format_args!("inject_{index}"), ty.span()))
            .collect();
        let arguments = inject.iter().zip(&names).map(|(ty, name)| {
            quote_spanned! {at(ty.span())=>
                let #name = <Self as ::pravel::Resolve<#ty, _>>::resolve(self).await?;
            }
        });
        quote_spanned! {span=>
            let __pravel_factory = #function;
            #(#arguments)*
            ::pravel::__private::finish_factory::<#token, _>(__pravel_factory(#(#names),*)).await
        }
    }

    /// Writes the value of `DEPTH`, computed from the types the provider depends on.
    fn expand_depth(&self) -> TokenStream {
        let span = at(self.token.span());
        let arc = |ty: &Type| quote_spanned!(at(ty.span())=> ::std::sync::Arc<#ty>);
        let dependencies = match self.recipe {
            Recipe::Value(_) => return quote_spanned!(span=> 0),
            Recipe::Class(class) => {
                quote_spanned!(at(class.span())=> <#class as ::pravel::Injectable>::Dependencies)
            }
            Recipe::Factory { inject, .. } => tuple(inject.iter().map(arc), span),
            Recipe::Existing(target) => tuple([arc(target)], span),
        };
        let span = match self.recipe {
            Recipe::Class(class) => at(class.span()),
            _ => span,
        };
        quote_spanned!(span=> ::pravel::dependency_depth::<#dependencies, Self, _>())
    }

    /// Writes the body of `resolve`.
    fn expand_resolve(&self) -> TokenStream {
        let name = &self.name;
        let span = at(self.token.span());
        match self.recipe {
            Recipe::Value(_) => quote_spanned! {span=>
                ::std::boxed::Box::pin(::std::future::ready(::std::result::Result::Ok(
                    ::std::clone::Clone::clone(&self.#name),
                )))
            },
            _ => quote_spanned!(span=> ::std::boxed::Box::pin(Self::#name(self))),
        }
    }
}

/// Tells whether a token is written `dyn Trait`.
pub fn is_trait_object(token: &Type) -> bool {
    matches!(ungrouped(token), Type::TraitObject(_))
}

/// Tells whether a token is a trait whose implementations can have lifecycle hooks. Closures have none, and rustc
/// infers their parameters only when the variable has the type of the token.
fn is_hookable_trait(token: &Type) -> bool {
    let Type::TraitObject(object) = ungrouped(token) else {
        return false;
    };
    !object.bounds.iter().any(|bound| match bound {
        TypeParamBound::Trait(bound) => {
            let name = bound
                .path
                .segments
                .last()
                .map(|segment| segment.ident.to_string());
            matches!(name.as_deref(), Some("Fn" | "FnMut" | "FnOnce"))
        }
        _ => false,
    })
}

/// Writes `let name = value;`.
pub fn binding(name: &Ident, value: &TokenStream) -> TokenStream {
    let span = name.span();
    let assignment = quote_spanned!(span=> let #name =);
    quote!(#assignment #value;)
}
