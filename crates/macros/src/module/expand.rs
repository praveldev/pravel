//! Writes the module struct, `impl Module` and one `impl Export` per export.

use proc_macro2::{Span, TokenStream};
use quote::{quote, quote_spanned};
use syn::{
    Fields, FieldsNamed, Generics, Ident, Item, ItemStruct, Type, Visibility, ext::IdentExt,
    parse_quote_spanned, spanned::Spanned,
};

use super::{
    generics::{marker, marker_value},
    global::{Globals, key},
    middleware,
    parse::Lists,
    provider::{Component, Provider, Recipe, Token},
    scope::{Scope, binding, is_trait_object},
};
use crate::{
    enhancer::{detect_hooks, import_detection, register_type},
    support::{Names, at, carried_attributes, display, tuple, with_attributes},
};

/// The parts of the expansion that grow with every provider, controller and export.
#[derive(Default)]
struct Parts {
    /// Fields added to the module struct.
    fields: Vec<(Ident, TokenStream)>,
    /// Statements of `create`, after the scope exists.
    create: TokenStream,
    /// Calls in `configure` that register global components.
    components: TokenStream,
    /// Calls in `configure` that register controllers.
    controllers: TokenStream,
    /// Calls in `configure` that bind middleware.
    middleware: TokenStream,
    /// One `(depth, function)` pair per provider, for its hooks.
    provider_hooks: Vec<TokenStream>,
    /// Hooks of global components, then of controllers.
    other_hooks: TokenStream,
}

impl Parts {
    /// Adds a field set from the variable of the same name.
    fn store(&mut self, name: &Ident, ty: TokenStream) {
        self.fields.push((name.clone(), ty));
    }

    /// Adds a field with the provider `ty`, which `create` resolves.
    fn share(&mut self, scope: &Scope, name: &Ident, ty: &Type) {
        self.create.extend(binding(name, &scope.resolve(ty)));
        self.store(name, quote_spanned!(at(ty.span())=> ::std::sync::Arc<#ty>));
    }
}

/// Writes everything for a valid module.
pub fn expand(class: &ItemStruct, lists: &Lists, globals: Globals) -> TokenStream {
    // Variables of the generated functions, which a provider must not be called.
    let mut names = Names::with_reserved(&[
        "scope",
        "create",
        "enhancers",
        "instance",
        "marker",
        "module",
        "probe",
        "controller",
        "this",
    ]);
    let module = &class.ident;
    let generics = &class.generics;
    let scope = Scope::new(
        module,
        generics,
        &lists.imports,
        &lists.providers,
        globals,
        &mut names,
    );
    let mut parts = Parts::default();
    for (position, provider) in lists.providers.iter().enumerate() {
        add_provider(&mut parts, &scope, position, provider, &mut names);
    }
    parts.create.extend(scope.expand_aliases());
    add_controllers(&mut parts, &lists.controllers, &mut names);
    let middleware = middleware::classes(&lists.middleware, &mut names);
    for (ty, name) in &middleware {
        parts.share(&scope, name, ty);
    }
    for binding in &lists.middleware {
        let calls = binding.expand(&middleware);
        parts.middleware.extend(quote!(#calls;));
    }
    let mut exports = Vec::new();
    for (index, ty) in lists.exports.iter().enumerate() {
        let export = names.unique(&format!("export_{index}"), ty.span());
        parts.share(&scope, &export, ty);
        let value = |module: TokenStream| quote_spanned!(at(ty.span())=> ::std::clone::Clone::clone(&#module.#export));
        exports.push(expand_export(module, generics, ty, globals, value));
    }
    exports.extend(expand_key(module, &class.vis, globals));

    let span = at(module.span());
    let mut definition = class.clone();
    add_fields(&mut definition, &parts.fields);
    add_marker(&mut definition);
    let user_fields = class.fields.iter().filter_map(|field| field.ident.as_ref());
    let needs_scope =
        !scope.slots.is_empty() || !parts.create.is_empty() || user_fields.clone().next().is_some();
    let scope_items = needs_scope.then(|| scope.expand());
    let create = needs_scope.then(|| expand_create(class, &scope, &parts, &mut names));
    let create = create.unwrap_or_else(|| expand_empty_create(class));
    let configure = expand_configure(&parts, module);
    let imports = expand_imports(lists, span);
    let middleware = middleware.iter().map(|(ty, _)| *ty);
    let outer = if globals == Globals::Off {
        Vec::new()
    } else {
        outer_depths(class, lists, middleware, &scope)
    };
    let cycle_check = expand_cycle_check(lists, &scope, outer, span);
    let (parameters, arguments, conditions) = generics.split_for_impl();
    // A constant cannot have parameters. Every module that imports a generic one checks it with its own arguments.
    // The constant of the module covers what `module_depth` does, and puts the error for a cycle in the user's code.
    let root_check = generics.params.is_empty().then(|| {
        quote_spanned! {span=>
            const _: ::std::primitive::usize = <#module as ::pravel::Module>::IMPORT_CYCLE_CHECK;
        }
    });
    let items = quote_spanned! {span=>
        #scope_items

        #[automatically_derived]
        impl #parameters ::pravel::Module for #module #arguments #conditions {
            type Imports = #imports;
            #cycle_check

            #create
            #configure
        }

        #(#exports)*
        #root_check
    };
    let items = with_attributes(&class.attrs, items);
    quote!(#definition #items)
}

/// Writes the constant that follows the imports and the providers, so that a cycle of either is an error at the entries
/// that form it. Values depend on nothing.
///
/// `outer` are the depths of everything else that injects, which only a global module can bring into a cycle.
fn expand_cycle_check(
    lists: &Lists,
    scope: &Scope,
    outer: Vec<TokenStream>,
    module: Span,
) -> Option<TokenStream> {
    let imports = lists.imports.iter();
    let imports =
        imports.map(|ty| quote_spanned!(at(ty.span())=> <#ty as ::pravel::ModuleDepth>::DEPTH));
    let providers = scope.slots.iter();
    let providers = providers
        .filter(|slot| !matches!(slot.recipe, Recipe::Value(_)))
        .map(|slot| scope.depth(slot.token));
    let mut depths = imports.chain(providers).chain(outer);
    let first = depths.next()?;
    Some(quote_spanned! {module=>
        const IMPORT_CYCLE_CHECK: ::std::primitive::usize = #first #(+ #depths)*;
    })
}

/// Writes the depth of every place that injects, except the providers.
fn outer_depths<'a>(
    class: &ItemStruct,
    lists: &'a Lists,
    middleware: impl Iterator<Item = &'a Type>,
    scope: &Scope,
) -> Vec<TokenStream> {
    let depth = |span: Span, dependencies: TokenStream| {
        let scope = scope.type_at(span);
        quote_spanned!(span=> ::pravel::dependency_depth::<#dependencies, #scope, _>())
    };
    let of_token = |ty: &Type| {
        let span = at(ty.span());
        depth(span, quote_spanned!(span=> (::std::sync::Arc<#ty>,)))
    };
    let of_class = |ty: &Type| {
        let span = at(ty.span());
        depth(
            span,
            quote_spanned!(span=> <#ty as ::pravel::Injectable>::Dependencies),
        )
    };
    let mut depths = Vec::new();
    for ty in &lists.controllers {
        let span = at(ty.span());
        let scope = scope.type_at(span);
        depths.push(of_class(ty));
        depths.push(quote_spanned! {span=>
            <<#ty as ::pravel::Controller>::Injectables
                as ::pravel::__private::InjectableList<#scope, _>>::DEPTH
        });
    }
    for provider in &lists.providers {
        match (&provider.token, &provider.recipe) {
            (Token::App(..), Recipe::Class(ty)) => depths.push(of_class(ty)),
            (Token::App(..), Recipe::Existing(ty)) => depths.push(of_token(ty)),
            _ => {}
        }
    }
    depths.extend(lists.exports.iter().chain(middleware).map(of_token));
    for field in &class.fields {
        let ty = &field.ty;
        let span = at(ty.span());
        let carried = carried_attributes(&field.attrs);
        let depth = depth(span, quote_spanned!(span=> (#ty,)));
        // A statement, because an expression cannot have the `#[cfg]` of the field.
        depths.push(quote_spanned!(span=> { #(#carried)* let __pravel_depth = #depth; 0 }));
    }
    depths
}

/// Adds what one entry of `providers` contributes to the struct, `create` and `configure`.
fn add_provider(
    parts: &mut Parts,
    scope: &Scope,
    position: usize,
    provider: &Provider,
    names: &mut Names,
) {
    if let Token::App(component, span) = provider.token {
        let name = names.unique(&format!("{}_{position}", component.function()), span);
        add_component(parts, scope, component, name, &provider.recipe);
        return;
    }
    let Some(slot) = scope.slots.iter().find(|slot| slot.position == position) else {
        return;
    };
    let (name, token) = (&slot.name, slot.token);
    let span = name.span();
    // Behind a trait, the hooks have a field of their own. One for the token as well would only repeat the errors about
    // a trait without `Send + Sync`.
    let is_stored = slot.register.is_none() && !(slot.class.is_some() && is_trait_object(token));
    // A value already is a field of the scope; everything else is created here.
    let value = match slot.recipe {
        // It has no hooks of its own, and `Scope::expand_aliases` creates it.
        Recipe::Existing(_) => return,
        Recipe::Value(_) => {
            quote_spanned!(span=> ::std::clone::Clone::clone(&__pravel_scope.#name))
        }
        _ => scope.call(name),
    };
    if is_stored {
        parts.create.extend(binding(name, &value));
        parts.store(name, quote_spanned!(span=> ::std::sync::Arc<#token>));
    } else if slot.class.is_some() {
        parts.create.extend(quote_spanned!(span=> let _ = #value;));
    }
    // Behind a trait, only the original instance has hooks. A test can replace it, and then there are none.
    let hooks = if let Some(register) = &slot.register {
        let ty = register_type(span);
        parts.store(register, quote_spanned!(span=> ::std::option::Option<#ty>));
        quote_spanned! {span=>
            if let ::std::option::Option::Some(__pravel_register) = &__pravel_this.#register {
                __pravel_register(__pravel_module);
            }
        }
    } else if let Some((class, kept)) = &slot.class {
        let instance = quote_spanned! {span=>
            ::std::option::Option::<&_>::cloned(::std::sync::OnceLock::get(&__pravel_scope.#kept))
        };
        parts.create.extend(binding(kept, &instance));
        let ty = quote_spanned!(span=> ::std::option::Option<::std::sync::Arc<#class>>);
        parts.store(kept, ty);
        let hooks = detect_hooks(&quote_spanned!(span=> __pravel_class));
        // The token may be the class itself under another name. A replacement then has the same hooks.
        let replaced = is_stored.then(|| {
            let hooks = detect_hooks(&quote_spanned!(span=> &__pravel_this.#name));
            quote_spanned!(span=> else { #hooks })
        });
        quote_spanned! {span=>
            if let ::std::option::Option::Some(__pravel_class) = &__pravel_this.#kept { #hooks } #replaced
        }
    } else {
        detect_hooks(&quote_spanned!(span=> &__pravel_this.#name))
    };
    let depth = scope.depth(slot.token);
    parts
        .provider_hooks
        .push(quote_spanned!(span=> (#depth, |__pravel_this, __pravel_module| { #hooks })));
}

/// Adds one `APP_*` entry.
fn add_component(
    parts: &mut Parts,
    scope: &Scope,
    component: Component,
    name: Ident,
    recipe: &Recipe,
) {
    let ty = match recipe {
        Recipe::Class(ty) | Recipe::Existing(ty) => ty,
        Recipe::Value(value) => {
            let span = at(value.span());
            let function = Ident::new(component.function(), span);
            let hooks = detect_hooks(&quote_spanned!(span=> &#name));
            parts.other_hooks.extend(quote_spanned! {span=>
                let #name = ::std::sync::Arc::new(#value);
                #hooks
            });
            parts.components.extend(quote_spanned! {span=>
                ::pravel::ModuleBuilder::#function(__pravel_module, #name);
            });
            return;
        }
        // Reported while parsing.
        Recipe::Factory { .. } => return,
    };
    let span = at(ty.span());
    let is_own = matches!(recipe, Recipe::Class(_));
    parts.create.extend(if is_own {
        expand_shared(&name, ty)
    } else {
        binding(&name, &scope.resolve(ty))
    });
    parts.store(&name, quote_spanned!(span=> ::std::sync::Arc<#ty>));
    if is_own {
        let hooks = detect_hooks(&quote_spanned!(span=> &self.#name));
        parts.other_hooks.extend(hooks);
    }
    let function = Ident::new(component.function(), span);
    parts.components.extend(quote_spanned! {span=>
        ::pravel::ModuleBuilder::#function(__pravel_module, ::std::clone::Clone::clone(&self.#name));
    });
}

/// Adds the controllers: first the enhancers of all of them, then the controllers themselves.
fn add_controllers(parts: &mut Parts, controllers: &[Type], names: &mut Names) {
    let Some(first) = controllers.first() else {
        return;
    };
    let first = at(first.span());
    parts.create.extend(quote_spanned! {first=>
        let mut __pravel_enhancers = ::pravel::__private::InjectableCache::default();
    });
    let mut instances = TokenStream::new();
    for ty in controllers {
        let span = at(ty.span());
        let name = names.of_type(ty);
        let injectables = names.with_suffix(&name, "injectables");
        parts.create.extend(quote_spanned! {span=>
            let #injectables: <#ty as ::pravel::Controller>::Injectables =
                ::pravel::__private::InjectableCache::create(&mut __pravel_enhancers, &__pravel_scope).await?;
        });

        // A field of type `<#ty as Controller>::Injectables` would turn one entry that is not a controller into
        // twenty errors about the module, so the struct keeps a function instead.
        let register = names.with_suffix(&name, "register");
        instances.extend(expand_shared(&name, ty));
        instances.extend(quote_spanned! {span=>
            let #register = {
                let __pravel_controller = ::std::clone::Clone::clone(&#name);
                ::std::boxed::Box::new(move |__pravel_module: &mut ::pravel::ModuleBuilder| {
                    ::pravel::ModuleBuilder::controller(
                        __pravel_module,
                        &__pravel_controller,
                        ::std::clone::Clone::clone(&#injectables),
                    );
                })
            };
        });

        parts.store(&name, quote_spanned!(span=> ::std::sync::Arc<#ty>));
        parts.store(&register, register_type(span));
        let hooks = detect_hooks(&quote_spanned!(span=> &self.#name));
        parts.other_hooks.extend(hooks);
        let call = quote_spanned!(span=> (self.#register)(__pravel_module););
        parts.controllers.extend(call);
    }
    parts.create.extend(instances);
}

/// Writes the statements that create the class `ty` and share it as the variable `name`.
fn expand_shared(name: &Ident, ty: &Type) -> TokenStream {
    let span = at(ty.span());
    // The type is on the variable: as an argument of `inject` it doubles every error.
    quote_spanned! {span=>
        let #name: #ty = ::pravel::inject(&__pravel_scope).await?;
        let #name = ::std::sync::Arc::new(#name);
    }
}

/// Adds the field that uses the type parameters of the module, if it has any.
pub fn add_marker(class: &mut ItemStruct) {
    let marker = marker(&class.generics, class.ident.span());
    add_fields(class, marker.as_slice());
}

/// Adds generated fields to the user's struct. A struct that gets none, or has fields without names, stays as it is.
fn add_fields(class: &mut ItemStruct, added: &[(Ident, TokenStream)]) {
    if added.is_empty() {
        return;
    }
    let mut fields = match &class.fields {
        Fields::Named(fields) => fields.clone(),
        Fields::Unit => FieldsNamed {
            brace_token: syn::token::Brace::default(),
            named: syn::punctuated::Punctuated::new(),
        },
        Fields::Unnamed(_) => return,
    };
    for (name, ty) in added {
        let span = name.span();
        fields.named.push(syn::Field {
            attrs: Vec::new(),
            vis: syn::Visibility::Inherited,
            mutability: syn::FieldMutability::None,
            ident: Some(name.clone()),
            colon_token: Some(syn::Token![:](span)),
            ty: parse_quote_spanned!(span=> #ty),
        });
    }
    class.fields = Fields::Named(fields);
    class.semi_token = None;
}

/// Writes `Module::create` for a module without providers, controllers, exports and fields.
fn expand_empty_create(class: &ItemStruct) -> TokenStream {
    let span = at(class.ident.span());
    let marker = marker_value(&class.generics, class.ident.span());
    quote_spanned! {span=>
        /// Creates the module, which has no providers. Never fails.
        async fn create(_: Self::Imports) -> ::pravel::Result<Self> {
            ::std::result::Result::Ok(Self { #marker })
        }
    }
}

/// Writes `Module::create`.
fn expand_create(
    class: &ItemStruct,
    scope: &Scope,
    parts: &Parts,
    names: &mut Names,
) -> TokenStream {
    let span = at(class.ident.span());
    let imports = tuple(scope.import_names(), span);
    let scope_creation = scope.expand_creation();
    let create = &parts.create;
    let mut user_values = TokenStream::new();
    let mut fields = TokenStream::new();
    for field in &class.fields {
        let Some(name) = &field.ident else {
            continue;
        };
        let ty = &field.ty;
        let ty_span = at(ty.span());
        let carried = carried_attributes(&field.attrs);
        let variable = names.unique(&format!("field_{}", name.unraw()), ty.span());
        user_values.extend(quote_spanned! {ty_span=>
            #(#carried)*
            let #variable = <#ty as ::pravel::ResolveFrom<_, _>>::resolve_from(&__pravel_scope).await?;
        });
        fields.extend(quote_spanned!(ty_span=> #(#carried)* #name: #variable,));
    }
    for (name, _) in &parts.fields {
        fields.extend(quote_spanned!(name.span()=> #name,));
    }
    fields.extend(marker_value(&class.generics, class.ident.span()));
    quote_spanned! {span=>
        /// Creates the providers, dependencies first. Fails when a constructor or factory fails.
        async fn create(#imports: Self::Imports) -> ::pravel::Result<Self> {
            #scope_creation
            #create
            #user_values
            ::std::result::Result::Ok(Self { #fields })
        }
    }
}

/// Writes `Module::configure`.
fn expand_configure(parts: &Parts, module: &Ident) -> TokenStream {
    let span = at(module.span());
    let import = import_detection();
    let provider_hooks = &parts.provider_hooks;
    let provider_hooks = (!provider_hooks.is_empty()).then(|| {
        quote_spanned! {span=>
            ::pravel::__private::register_by_depth(&**self, __pravel_module, [#(#provider_hooks,)*]);
        }
    });
    let own_hooks = detect_hooks(&quote_spanned!(span=> self));
    let Parts {
        components,
        controllers,
        middleware,
        other_hooks,
        ..
    } = parts;
    quote_spanned! {span=>
        /// Registers the hooks that the providers, the controllers and the module turn out to have,
        /// then the global components, the controllers and the middleware.
        fn configure(self: &::std::sync::Arc<Self>, __pravel_module: &mut ::pravel::ModuleBuilder) {
            #import
            #provider_hooks
            #other_hooks
            #own_hooks
            #components
            #controllers
            #middleware
        }
    }
}

/// Writes the tuple type of the imported modules.
///
/// rustc reports an entry that is not a module on the whole tuple. The tuple therefore stands at the entry when there
/// is one, and at the key `imports` when there are several.
fn expand_imports(lists: &Lists, module: Span) -> TokenStream {
    let span = match (lists.imports.as_slice(), &lists.imports_key) {
        ([only], _) => at(only.span()),
        (_, Some(key)) => at(key.span()),
        (_, None) => module,
    };
    let types = lists.imports.iter();
    tuple(
        types.map(|ty| quote_spanned!(at(ty.span())=> ::std::sync::Arc<#ty>)),
        span,
    )
}

/// Writes `impl Export` for one export, or the implementation of `Global` in a global module. `value` writes what the
/// function returns, given the module.
fn expand_export(
    module: &Ident,
    generics: &Generics,
    ty: &Type,
    globals: Globals,
    value: impl Fn(TokenStream) -> TokenStream,
) -> TokenStream {
    let span = at(ty.span());
    let (parameters, arguments, conditions) = generics.split_for_impl();
    let doc = format!("Returns the shared `{}`.", display(ty));
    if globals == Globals::Is {
        let key = key(module);
        let value = value(quote_spanned!(span=> __pravel_module));
        return quote_spanned! {span=>
            #[automatically_derived]
            impl ::pravel::Global<#key> for #ty {
                type Module = #module;

                #[doc = #doc]
                fn export(__pravel_module: &#module) -> ::std::sync::Arc<Self> {
                    #value
                }
            }
        };
    }
    let value = value(quote_spanned!(span=> self));
    quote_spanned! {span=>
        #[automatically_derived]
        impl #parameters ::pravel::Export<#ty> for #module #arguments #conditions {
            #[doc = #doc]
            fn export(&self) -> ::std::sync::Arc<#ty> {
                #value
            }
        }
    }
}

/// Writes the type that a global module puts into its implementations of `Global`, which may be for foreign types. It is
/// as visible as the module, which those name.
fn expand_key(module: &Ident, visibility: &Visibility, globals: Globals) -> Option<TokenStream> {
    let span = at(module.span());
    let key = key(module);
    let doc = format!("Marks what the global module `{module}` exports.");
    (globals == Globals::Is).then(|| {
        quote_spanned! {span=>
            #[doc = #doc]
            #[doc(hidden)]
            #visibility struct #key;
        }
    })
}

/// Writes implementations without behaviour for a module that has errors, so that modules using it have none.
pub fn stand_in(item: &Item, lists: &Lists, globals: Globals) -> TokenStream {
    let (name, visibility, generics, attributes) = match item {
        Item::Struct(class) => (&class.ident, &class.vis, &class.generics, &class.attrs),
        Item::Enum(item) => (&item.ident, &item.vis, &item.generics, &item.attrs),
        _ => return TokenStream::new(),
    };
    // A type with a lifetime cannot implement `Module`, which is `'static`.
    if generics.lifetimes().next().is_some() {
        return TokenStream::new();
    }
    // The struct as written may not be `Send + Sync + 'static`, which would add errors to the one already reported.
    let mut generics = generics.clone();
    for parameter in generics.type_params_mut() {
        let span = at(parameter.ident.span());
        parameter
            .bounds
            .push(parse_quote_spanned!(span=> ::std::marker::Send));
        parameter
            .bounds
            .push(parse_quote_spanned!(span=> ::std::marker::Sync));
        parameter.bounds.push(parse_quote_spanned!(span=> 'static));
    }
    let (parameters, arguments, conditions) = generics.split_for_impl();
    let span = at(name.span());
    let imports = expand_imports(lists, span);
    let value = |_| quote_spanned!(span=> ::std::process::abort());
    let exports = lists.exports.iter();
    let exports = exports.map(|ty| expand_export(name, &generics, ty, globals, value));
    let key = expand_key(name, visibility, globals);
    let items = quote_spanned! {span=>
        #[automatically_derived]
        impl #parameters ::pravel::Module for #name #arguments #conditions {
            type Imports = #imports;

            /// Stands in for a module that has errors.
            async fn create(_: Self::Imports) -> ::pravel::Result<Self> {
                ::std::future::pending().await
            }
        }
        #(#exports)*
        #key
    };
    with_attributes(attributes, items)
}
