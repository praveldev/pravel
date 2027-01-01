//! `#[injectable]`, and the constructor reading it shares with `#[controller]`.

mod constructor;
mod fallback;
mod fields;
mod methods;
#[cfg(test)]
mod methods_tests;
#[cfg(test)]
mod tests;
mod trait_block;

use proc_macro2::{Span, TokenStream};
use quote::{ToTokens, quote, quote_spanned};
use syn::{
    ExprAssign, FnArg, Generics, Ident, ImplItem, ImplItemFn, Item, ItemImpl, ItemStruct,
    ReturnType, Type, spanned::Spanned,
};

pub use constructor::{creator_name, take_constructor};
pub use fallback::fallback;
pub use fields::suggest_owned;
pub use methods::reject_methods;

use fields::read_fields;

use crate::hooks::take_hooks;
use crate::receiver::add_receivers;
use crate::support::{
    Errors, at, carried_attributes, display, first_type_argument, generated, is_attribute, is_self,
    parse_item, reject_cfg, tuple, type_name, ungrouped, with_attributes,
};

/// Largest number of constructor parameters or injected fields, the size of the tuples `pravel-core` supports.
const MAX_DEPENDENCIES: usize = 16;

/// The error for a struct with both `#[injectable]` and `#[module]`.
pub const WITH_MODULE: &str =
    "pravel creates a module itself and injects its fields. Remove `#[injectable]`";

/// How a class is created.
pub enum Creation {
    /// From its fields, which are all dependencies, except markers.
    Fields(InjectedFields),
    /// By calling `new`.
    New(Constructor),
    /// Unknown, because the constructor or a field has an error that is already reported.
    Invalid,
}

/// What `#[injectable]` needs to know about the fields of a struct.
pub struct InjectedFields {
    dependencies: Vec<Type>,
    /// The names of the fields, or `None` for a tuple struct.
    names: Option<Vec<Ident>>,
    /// For every field, whether it is a `PhantomData`, which is written and not injected.
    markers: Vec<bool>,
    /// Attributes for the `impl`, collected from the fields.
    carried: Vec<TokenStream>,
    span: Span,
}

/// What the macros need to know about the function `new`.
pub struct Constructor {
    dependencies: Vec<Type>,
    is_async: bool,
    is_fallible: bool,
    /// Position of the parameter that takes the context of the request, which is not a dependency.
    context: Option<usize>,
    /// Attributes for the generated items that name the parameter types or call `new`.
    carried: Vec<TokenStream>,
    span: Span,
}

/// How long an instance lives, which decides the trait that creates it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// As long as the application: `Injectable`.
    Singleton,
    /// As long as a request: `RequestScoped`.
    Request,
}

impl Scope {
    /// Reads the arguments of `#[injectable]`. Anything but `scope = REQUEST` is reported.
    fn read(arguments: &TokenStream, errors: &mut Errors) -> Self {
        if arguments.is_empty() {
            return Self::Singleton;
        }
        match syn::parse2::<ExprAssign>(arguments.clone()) {
            Ok(argument) if display(&argument.left) == "scope" => {
                let scope = display(&argument.right);
                if matches!(scope.as_str(), "REQUEST" | "pravel::REQUEST") {
                    return Self::Request;
                }
                let message = format!("only `scope = REQUEST` is supported; {scope} is not");
                errors.push(argument.right, message);
            }
            _ => errors.push(arguments, "`#[injectable]` takes only `scope = REQUEST`"),
        }
        Self::Singleton
    }
}

/// Expands `#[injectable]`.
pub fn expand(arguments: &TokenStream, item: TokenStream) -> TokenStream {
    let mut errors = Errors::default();
    let scope = Scope::read(arguments, &mut errors);
    let mut item = match parse_item(item, &mut errors) {
        Ok(item) => item,
        Err(expansion) => return expansion,
    };
    let implementation = match &mut item {
        Item::Impl(block)
            if block
                .attrs
                .iter()
                .any(|one| is_attribute(one, "controller")) =>
        {
            errors.add(syn::Error::new(Span::call_site(), with_controller(block)));
            TokenStream::new()
        }
        Item::Impl(block) => {
            if scope == Scope::Request
                && block.trait_.is_some()
                && !constructor::has_constructor(block)
            {
                let message = "a request-scoped class is created by `new`: write `#[injectable(scope = REQUEST)]` on \
                               the `impl` block of the class that contains it";
                errors.push(arguments, message);
            }
            let discoverable = methods::take_methods(block, scope, &mut errors);
            let Ok(implementation) = expand_impl(block, scope, &mut errors) else {
                return errors.to_compile_errors();
            };
            // Last, because the hooks tell whether the block declares its class.
            let hooks = take_hooks(block, scope, &mut errors);
            with_attributes(&block.attrs, quote!(#implementation #discoverable #hooks))
        }
        Item::Struct(class) if class.attrs.iter().any(|one| is_attribute(one, "module")) => {
            errors.add(syn::Error::new(Span::call_site(), WITH_MODULE));
            TokenStream::new()
        }
        Item::Struct(class) => {
            if scope == Scope::Request {
                let message = "a request-scoped class needs the request: write `#[injectable(scope = REQUEST)]` on an \
                               `impl` block with `new`";
                errors.push(arguments, message);
            }
            with_attributes(&class.attrs, expand_struct(class, scope, &mut errors))
        }
        other => {
            wrong_item(item_name(other), &mut errors);
            TokenStream::new()
        }
    };
    let errors = errors.to_compile_errors();
    quote!(#item #implementation #errors)
}

/// Implements the trait of `scope` with the `constructor` or the `new` of an `impl` block. Fails when the class of a
/// `constructor` cannot be declared.
fn expand_impl(block: &mut ItemImpl, scope: Scope, errors: &mut Errors) -> Result<TokenStream, ()> {
    if block.trait_.is_some() {
        return trait_block::expand(block, scope, errors);
    }
    let declared = take_constructor(block, scope, errors)?;
    add_receivers(block, |_| false);
    if let Some((class, creation)) = declared {
        let implementation = implement(&block.generics, &block.self_ty, &creation, scope);
        return Ok(quote!(#class #implementation));
    }
    let Some(creation) = read_constructor(block, scope, errors) else {
        // The class is declared elsewhere, and this block has further functions, or it is empty.
        if scope == Scope::Singleton {
            let class = fallback(block, errors);
            let check = trait_block::check(block);
            return Ok(quote!(#class #check));
        }
        let message = format!(
            "`{}` has no `new` in this block, and a request-scoped class is created by it. Add `fn new(..) -> Self`. \
             Other functions of the class go in an `impl` block without the attribute",
            display(&block.self_ty)
        );
        errors.push(&block.self_ty, message);
        return Ok(TokenStream::new());
    };
    if scope == Scope::Request {
        for item in &mut block.items {
            if let ImplItem::Fn(new) = item
                && new.sig.ident == "new"
            {
                for parameter in &mut new.sig.inputs {
                    if let FnArg::Typed(parameter) = parameter {
                        parameter.attrs.retain(|one| !is_attribute(one, "context"));
                    }
                }
            }
        }
    }
    Ok(implement(&block.generics, &block.self_ty, &creation, scope))
}

/// Tells whether a type is written `&ExecutionContext`.
fn is_borrowed_context(ty: &Type) -> bool {
    matches!(ungrouped(ty), Type::Reference(reference)
        if type_name(&reference.elem).is_some_and(|name| name == "ExecutionContext"))
}

/// Implements `Injectable` for a struct, whose fields are all injected, except markers. A request-scoped one has an
/// error, and gets a stand-in.
fn expand_struct(class: &ItemStruct, scope: Scope, errors: &mut Errors) -> TokenStream {
    let creation = match scope {
        Scope::Singleton => read_fields(class, "struct", errors),
        Scope::Request => Creation::Invalid,
    };
    let name = &class.ident;
    let (_, arguments, _) = class.generics.split_for_impl();
    let self_ty = Type::Verbatim(quote!(#name #arguments));
    implement(&class.generics, &self_ty, &creation, scope)
}

/// Returns the error for a block with both `#[injectable]` and `#[controller]`.
///
/// Without `new`, the struct may or may not have the attribute; no macro can see that from here. The class gets no
/// stand-in for `Injectable`, which would conflict with the attribute on the struct.
pub fn with_controller(block: &ItemImpl) -> &'static str {
    if find_new(block).is_some() || constructor::has_constructor(block) {
        "`#[controller]` already makes the class injectable. Remove `#[injectable]`"
    } else {
        "`#[injectable]` does not belong on this block, because it has no `new`. Remove it here and put it on the \
         struct, if it is not there yet"
    }
}

/// Returns the function `new` of a block.
fn find_new(block: &ItemImpl) -> Option<&ImplItemFn> {
    block.items.iter().find_map(|item| match item {
        ImplItem::Fn(function) if function.sig.ident == "new" => Some(function),
        _ => None,
    })
}

/// Reports `#[injectable]` on something that is not a class.
fn wrong_item(tokens: TokenStream, errors: &mut Errors) {
    errors.push(
        tokens,
        "`#[injectable]` goes on a struct, or on the `impl X` block that contains `constructor` or `new`",
    );
}

/// Returns the tokens that stand for an item in an error: its name, or all of it when it has none.
pub fn item_name(item: &Item) -> TokenStream {
    match item {
        Item::Const(item) => item.ident.to_token_stream(),
        Item::Enum(item) => item.ident.to_token_stream(),
        Item::Fn(item) => item.sig.ident.to_token_stream(),
        Item::Mod(item) => item.ident.to_token_stream(),
        Item::Static(item) => item.ident.to_token_stream(),
        Item::Struct(item) => item.ident.to_token_stream(),
        Item::Trait(item) => item.ident.to_token_stream(),
        Item::Type(item) => item.ident.to_token_stream(),
        Item::Union(item) => item.ident.to_token_stream(),
        other => other.to_token_stream(),
    }
}

/// Finds and checks the function `new` of an `impl` block. Returns `None` when there is none.
pub fn read_constructor(block: &ItemImpl, scope: Scope, errors: &mut Errors) -> Option<Creation> {
    let new = find_new(block)?;
    let has_no_cfg = reject_cfg(&new.attrs, "`new`", "`impl` block", errors);
    let signature = check_signature(new, scope, errors).filter(|_| has_no_cfg);
    let is_fallible = check_return_type(new, &block.self_ty, errors);
    Some(match (signature, is_fallible) {
        (Some((dependencies, context)), Some(is_fallible)) => Creation::New(Constructor {
            dependencies,
            is_async: new.sig.asyncness.is_some(),
            is_fallible,
            context,
            carried: carried_attributes(&new.attrs),
            span: new.sig.ident.span(),
        }),
        _ => Creation::Invalid,
    })
}

/// Returns the types of the dependencies of `new` and the position of the context, or `None` after reporting what is
/// wrong with them.
fn check_signature(
    new: &ImplItemFn,
    scope: Scope,
    errors: &mut Errors,
) -> Option<(Vec<Type>, Option<usize>)> {
    const MESSAGE: &str =
        "`new` must be an associated function without generics, with at most 16 parameters";
    let mut own = Errors::default();
    let mut dependencies = Vec::new();
    let mut context = None;
    if !new.sig.generics.params.is_empty() {
        own.push(&new.sig.generics, MESSAGE);
    }
    for (index, parameter) in new.sig.inputs.iter().enumerate() {
        let ty = match parameter {
            FnArg::Receiver(receiver) => {
                own.push(receiver, MESSAGE);
                continue;
            }
            FnArg::Typed(parameter) => {
                reject_cfg(&parameter.attrs, "a parameter", "`impl` block", &mut own);
                let mut attributes = parameter.attrs.iter();
                if scope == Scope::Request && attributes.any(|one| is_attribute(one, "context")) {
                    if context.replace(index).is_some() {
                        own.push(parameter, "`new` takes the context once");
                    } else if !is_borrowed_context(&parameter.ty) {
                        let message = "the context is borrowed: write `&ExecutionContext`";
                        own.push(&parameter.ty, message);
                    }
                    continue;
                }
                &*parameter.ty
            }
        };
        match ty {
            _ if is_borrowed_context(ty) => {
                let message = "only a request-scoped class takes the context: put `#[context]` on this parameter and \
                               `#[injectable(scope = REQUEST)]` on the block";
                own.push(ty, message);
            }
            Type::Reference(reference) => {
                let owned = suggest_owned(&reference.elem);
                let message = format!("constructor parameters are owned: write {owned}");
                own.push(ty, message);
            }
            Type::ImplTrait(_) => {
                own.push(ty, MESSAGE);
            }
            _ => dependencies.push(ty.clone()),
        }
    }
    if let Some(parameter) = new
        .sig
        .inputs
        .iter()
        .nth(MAX_DEPENDENCIES + usize::from(context.is_some()))
    {
        own.push(parameter, MESSAGE);
    }
    let is_valid = own.is_empty();
    errors.extend(own);
    is_valid.then_some((dependencies, context))
}

/// Tells whether `new` returns a `Result`, or `None` after reporting another return type.
fn check_return_type(new: &ImplItemFn, self_ty: &Type, errors: &mut Errors) -> Option<bool> {
    const MESSAGE: &str = "`new` must return `Self` or `Result<Self, _>`";
    let ReturnType::Type(_, ty) = &new.sig.output else {
        errors.push(&new.sig.ident, MESSAGE);
        return None;
    };
    if is_self(ty, self_ty) {
        return Some(false);
    }
    let is_result = type_name(ty).is_some_and(|name| name == "Result")
        && first_type_argument(ty).is_none_or(|value| is_self(value, self_ty));
    if !is_result {
        errors.push(ty, MESSAGE);
    }
    is_result.then_some(true)
}

/// Writes `impl Injectable` for a class, or `impl RequestScoped` for a request-scoped one.
pub fn implement(
    generics: &Generics,
    self_ty: &Type,
    creation: &Creation,
    scope: Scope,
) -> TokenStream {
    let span = at(self_ty.span());
    let (parameters, _, conditions) = generics.split_for_impl();
    let (on_impl, on_items) = match creation {
        Creation::Fields(fields) => (fields.carried.as_slice(), &[][..]),
        Creation::New(new) => (&[][..], new.carried.as_slice()),
        Creation::Invalid => (&[][..], &[][..]),
    };
    let (dependencies, pattern, doc, body) = match creation {
        Creation::Fields(fields) => fields.expand(),
        Creation::Invalid => (
            quote!(()),
            quote!(()),
            "Stands in for a constructor that has an error.",
            quote_spanned!(span=> ::std::future::pending().await),
        ),
        Creation::New(new) => new.expand(),
    };
    let (creator, function) = match scope {
        Scope::Singleton => (
            quote_spanned!(span=> Injectable),
            quote_spanned!(span=> inject(#pattern: Self::Dependencies)),
        ),
        Scope::Request => (
            quote_spanned!(span=> RequestScoped),
            quote_spanned! {span=>
                create(#pattern: Self::Dependencies, __pravel_ctx: &::pravel::ExecutionContext)
            },
        ),
    };
    quote_spanned! {span=>
        #[automatically_derived]
        #(#on_impl)*
        impl #parameters ::pravel::#creator for #self_ty #conditions {
            #(#on_items)*
            type Dependencies = #dependencies;

            #[doc = #doc]
            #[allow(clippy::unused_async_trait_impl)]
            #(#on_items)*
            async fn #function -> ::pravel::Result<Self> {
                #body
            }
        }
    }
}

/// Writes the tuple type, the pattern that takes it apart and the values of the dependencies.
///
/// rustc reports a type that cannot be injected on the whole tuple. A tuple of one therefore stands at that type. A
/// longer one stands at `owner`, and each value goes through a function that reports its own type.
fn expand_dependencies(
    types: &[Type],
    owner: Span,
) -> (TokenStream, TokenStream, Vec<TokenStream>) {
    let names: Vec<_> = types
        .iter()
        .enumerate()
        .map(|(index, ty)| generated(format_args!("arg_{index}"), ty.span()))
        .collect();
    let pattern = tuple(&names, at(owner));
    if let [only] = types {
        let values = names.iter().map(ToTokens::to_token_stream).collect();
        return (tuple([only], only.span()), pattern, values);
    }
    let values = names
        .iter()
        .map(|name| quote_spanned!(name.span()=> ::pravel::__private::injected(#name)));
    (tuple(types, owner), pattern, values.collect())
}

impl InjectedFields {
    /// Returns the dependency tuple, the pattern that takes it apart, the description and the struct literal.
    fn expand(&self) -> (TokenStream, TokenStream, &'static str, TokenStream) {
        let span = at(self.span);
        let (dependencies, pattern, values) = expand_dependencies(&self.dependencies, self.span);
        if self.markers.is_empty() {
            let doc = "Creates the instance, which has no fields. Never fails.";
            let body = quote_spanned!(span=> ::std::result::Result::Ok(Self {}));
            return (dependencies, pattern, doc, body);
        }
        let mut injected = values.into_iter();
        let values = self.markers.iter().filter_map(|is_marker| {
            if *is_marker {
                Some(quote_spanned!(span=> ::std::marker::PhantomData))
            } else {
                injected.next()
            }
        });
        let instance = match &self.names {
            Some(names) => quote_spanned!(span=> Self { #(#names: #values),* }),
            None => quote_spanned!(span=> Self(#(#values),*)),
        };
        let doc = "Creates the instance from its dependencies. Never fails.";
        let body = quote_spanned!(span=> ::std::result::Result::Ok(#instance));
        (dependencies, pattern, doc, body)
    }
}

impl Constructor {
    /// Returns the dependency tuple, the pattern that takes it apart, the description and the call of `new`.
    fn expand(&self) -> (TokenStream, TokenStream, &'static str, TokenStream) {
        let span = at(self.span);
        let (dependencies, pattern, mut values) =
            expand_dependencies(&self.dependencies, self.span);
        if let Some(position) = self.context {
            values.insert(position, quote_spanned!(span=> __pravel_ctx));
        }
        let mut call = quote_spanned!(span=> Self::new(#(#values),*));
        if self.is_async {
            call = quote_spanned!(span=> #call.await);
        }
        let (doc, body) = if self.is_fallible {
            let body = quote_spanned! {span=>
                let __pravel_instance = #call?;
                ::std::result::Result::Ok(__pravel_instance)
            };
            ("Calls `new`. Fails when it fails.", body)
        } else {
            let body = quote_spanned!(span=> ::std::result::Result::Ok(#call));
            ("Calls `new`. Never fails.", body)
        };
        (dependencies, pattern, doc, body)
    }
}
