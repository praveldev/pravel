//! The class of a block without `constructor`: an empty one, unless one is declared.

use std::hash::{DefaultHasher, Hash, Hasher};

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, quote_spanned};
use syn::{Generics, Ident, ItemImpl, ItemStruct, ext::IdentExt};

use super::{Scope, fields::read_fields, implement};
use crate::receiver::{is_hook, reads_field};
use crate::support::{Errors, at, generated, type_path};

/// Writes an empty class with the name of the block's class, behind a glob import. A struct of that name in the module,
/// or an import by name, shadows it, so it is the class only when there is no other.
///
/// Writes nothing when the class surely is, or should be, declared elsewhere: it has type arguments or fields, or the
/// block implements a lifecycle hook.
pub fn fallback(block: &ItemImpl, errors: &mut Errors) -> TokenStream {
    let path = block.trait_.as_ref().map(|(_, path, _)| path);
    let Some(name) = plain_name(block) else {
        return TokenStream::new();
    };
    if path.is_some_and(is_hook) || reads_field(block) {
        return TokenStream::new();
    }
    let span = at(name.span());
    let module = module_name(block, name);
    let check = check_class(name, &module, span);
    let docs = block.attrs.iter().filter(|one| one.path().is_ident("doc"));
    // A unit struct would also export a value, which a struct with fields does not shadow. The tokens stand at the user's
    // name, or rustc would not report a class that is never used.
    let class = quote_spanned!(name.span()=> #(#docs)* pub struct #name {});
    let class = match syn::parse2::<ItemStruct>(class) {
        Ok(class) => class,
        Err(error) => {
            errors.add(error);
            return TokenStream::new();
        }
    };
    let creation = read_fields(&class, "`impl` block", errors);
    let implementation = implement(
        &Generics::default(),
        &block.self_ty,
        &creation,
        Scope::Singleton,
    );
    quote_spanned! {span=>
        #[allow(non_snake_case)]
        mod #module {
            // For the links in the documentation.
            #[allow(unused_imports)]
            use super::*;
            #[allow(unreachable_pub, clippy::empty_structs_with_brackets)]
            #class
            // rustc would name this class next to the one that is not injectable.
            #[diagnostic::do_not_recommend]
            #implementation
        }
        #[allow(unused_imports, unreachable_pub)]
        pub use #module::*;
        #check
    }
}

/// Writes the two checks that find a block which declares an empty class by mistake.
///
/// The first one makes rustc's `dead_code` report an empty class that nobody names. The lint would also report one that
/// is shadowed, so the class that the block means uses it, in a function that lives as long as that class. When it is the
/// empty class itself, that is no use.
///
/// The second one warns when the empty class hides one of the module around it. That happens to a block in the body of a
/// function: the glob import of the body comes before the names of the module. `super` leads out of the body, to the
/// module. The class that it has under the name, or `__PravelNothing`, is compared with the one that the block means:
/// rustc takes the first of the methods that fits.
fn check_class(name: &Ident, module: &Ident, span: Span) -> TokenStream {
    let enclosing = Ident::new(&format!("{module}_enclosing"), module.span());
    let note = format!(
        "this block is in the body of a function, so it declares a new class and does not reach the `{name}` of the \
         module. Move it out of the function, or add `fn constructor();` when a new class is meant",
    );
    quote_spanned! {span=>
        #[allow(non_snake_case)]
        mod #enclosing {
            pub(super) struct __PravelNothing;
            pub(super) trait __PravelEnclosing {
                type Class;
            }
            const _: () = {
                type #name = __PravelNothing;
                const _: () = {
                    #[allow(unused_imports)]
                    use super::*;
                    impl __PravelEnclosing for __PravelNothing {
                        type Class = #name;
                    }
                };
            };
        }
        const _: () = {
            trait __PravelClass {
                fn __pravel_use();
            }
            impl __PravelClass for #name {
                fn __pravel_use() {
                    let _ = ::std::marker::PhantomData::<#module::#name>;
                }
            }
            impl __PravelClass for #enclosing::__PravelNothing {
                fn __pravel_use() {}
            }
            let _: fn() = <#enclosing::__PravelNothing as __PravelClass>::__pravel_use;

            struct __PravelPair<A, B>(::std::marker::PhantomData<(A, B)>);
            impl __PravelPair<#module::#name, #module::#name> {
                fn __pravel_compare(&self) {}
            }
            impl __PravelPair<#module::#name, #enclosing::__PravelNothing> {
                fn __pravel_compare(&self) {}
            }
            trait __PravelHidden {
                #[deprecated(note = #note)]
                fn __pravel_compare(&self) {}
            }
            impl<B> __PravelHidden for __PravelPair<#module::#name, B> {}
            trait __PravelDeclared {
                fn __pravel_compare(&self) {}
            }
            impl<A, B> __PravelDeclared for &__PravelPair<A, B> {}
            fn __pravel_check() {
                type __PravelFound = <#enclosing::__PravelNothing as #enclosing::__PravelEnclosing>::Class;
                (&__PravelPair::<#name, __PravelFound>(::std::marker::PhantomData)).__pravel_compare();
            }
        };
    }
}

/// Returns the class of a block when it is a name alone, without a path or type arguments.
fn plain_name(block: &ItemImpl) -> Option<&Ident> {
    let path = type_path(&block.self_ty)?;
    path.get_ident().filter(|name| *name != "Self")
}

/// Returns the name of the hidden module: the class and the trait, for the reader, and a hash of the block. Two blocks of
/// one class may differ in a constant or a type only.
fn module_name(block: &ItemImpl, name: &Ident) -> Ident {
    let mut text = name.unraw().to_string();
    if let Some((_, path, _)) = &block.trait_
        && let Some(segment) = path.segments.last()
    {
        text = format!("{text}_{}", segment.ident.unraw());
    }
    // Its keys are fixed, so every build gives the same name.
    let mut hasher = DefaultHasher::new();
    block.to_token_stream().to_string().hash(&mut hasher);
    let hash = hasher.finish();
    generated(format!("no_constructor_{text}_{hash:016x}"), name.span())
}
