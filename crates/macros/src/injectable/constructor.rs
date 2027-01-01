//! `fn constructor(..);` in an `impl` block, which declares the struct and its dependencies.

use proc_macro2::TokenStream;
use quote::{ToTokens, quote, quote_spanned};
use syn::{
    Attribute, Block, Field, FnArg, Ident, ImplItem, ItemImpl, ItemStruct, Pat, ReturnType,
    Signature, Token, Type, Visibility,
    parse::{Parse, ParseStream},
    parse_quote_spanned,
    spanned::Spanned,
};

use super::{Creation, Scope, fields::read_fields, find_new};
use crate::controller::is_single_value;
use crate::receiver::takes_self;
use crate::support::{
    Errors, at, display, first_type_argument, is_phantom_data, type_name, ungrouped,
};

/// A function called `constructor`, with or without a body.
struct Declaration {
    attributes: Vec<Attribute>,
    visibility: Visibility,
    signature: Signature,
    body: Option<Block>,
}

impl Parse for Declaration {
    /// Reads a function without a body.
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let attributes = input.call(Attribute::parse_outer)?;
        let (visibility, signature) = (input.parse()?, input.parse()?);
        input.parse::<Token![;]>()?;
        Ok(Self {
            attributes,
            visibility,
            signature,
            body: None,
        })
    }
}

impl Declaration {
    /// Recognises the constructor. With a body and `self`, it is an ordinary method. With a body in a block where
    /// `may_have_body` holds, it is an ordinary function.
    fn read(item: &ImplItem, may_have_body: bool) -> Option<Self> {
        let declaration = match item {
            ImplItem::Verbatim(tokens) => syn::parse2::<Self>(tokens.clone()).ok()?,
            ImplItem::Fn(function) if !may_have_body && function.sig.receiver().is_none() => Self {
                attributes: function.attrs.clone(),
                visibility: function.vis.clone(),
                signature: function.sig.clone(),
                body: Some(function.block.clone()),
            },
            _ => return None,
        };
        (declaration.signature.ident == "constructor").then_some(declaration)
    }

    /// Returns the first token that a list of dependencies does not have, except for a return type.
    fn unexpected(&self) -> Option<TokenStream> {
        let signature = &self.signature;
        let generics = &signature.generics;
        let found = [
            signature.constness.map(ToTokens::into_token_stream),
            signature.asyncness.map(ToTokens::into_token_stream),
            signature.unsafety.map(ToTokens::into_token_stream),
            signature.abi.as_ref().map(ToTokens::to_token_stream),
            (!generics.params.is_empty()).then(|| generics.to_token_stream()),
            signature.receiver().map(ToTokens::to_token_stream),
            generics
                .where_clause
                .as_ref()
                .map(ToTokens::to_token_stream),
            self.body.as_ref().map(ToTokens::to_token_stream),
        ];
        found.into_iter().flatten().next()
    }

    /// Returns the fields that the parameters become. What is not a plain name is reported, and
    /// left out when it contains no name.
    fn fields(&self, errors: &mut Errors) -> Vec<Field> {
        let mut fields = Vec::new();
        for input in &self.signature.inputs {
            let FnArg::Typed(parameter) = input else {
                continue;
            };
            let name = match &*parameter.pat {
                Pat::Ident(pattern) => Some(pattern),
                _ => None,
            };
            let is_plain = name.is_some_and(|name| {
                name.by_ref.is_none() && name.mutability.is_none() && name.subpat.is_none()
            });
            if !is_plain {
                let message = "a dependency has a plain name, which becomes the field";
                errors.push(&parameter.pat, message);
            }
            fields.extend(name.map(|name| Field {
                attrs: parameter.attrs.clone(),
                vis: Visibility::Inherited,
                mutability: syn::FieldMutability::None,
                ident: Some(name.ident.clone()),
                colon_token: Some(parameter.colon_token),
                ty: field_type(&name.ident, &parameter.ty, errors),
            }));
        }
        fields
    }
}

/// Returns the type of the field for a dependency called `name`: `Arc<T>` for a class `T`. What has an `Arc` already is
/// left as it is, and so is what is injected without one.
///
/// This goes by names. No trait can decide it, because the implementation for every class `T` would also be one for
/// `Arc<T>`.
fn field_type(name: &Ident, ty: &Type, errors: &mut Errors) -> Type {
    let ty = unparenthesized(ty);
    let last = type_name(ty);
    if is_phantom_data(ty) || last.is_some_and(|last| last == "Arc" || last == "Reflector") {
        return ty.clone();
    }
    let plain = plain_type(ty);
    let is_plain = plain.to_string() == ungrouped(ty).to_token_stream().to_string();
    if let (Some(value), true) = (
        first_type_argument(ty),
        last.is_some_and(|last| last == "Option"),
    ) {
        let message = format!(
            "there is no optional dependency. Provide `{}`, or declare the struct and create the value in \
             `fn new(..) -> Self`",
            display(plain_type(value))
        );
        errors.push(ty, message);
        return ty.clone();
    }
    let is_unsized =
        matches!(ungrouped(ty), Type::Slice(_)) || last.is_some_and(|last| last == "str");
    if is_value(&plain) {
        let message = format!(
            "`{}` is a value, not a class. Give it a type of its own and provide that, or declare the struct and \
             create the value in `fn new(..) -> Self`",
            display(&plain)
        );
        errors.push(ty, message);
        if is_plain && !is_unsized {
            // The methods use the value.
            return ty.clone();
        }
    } else if !is_plain {
        let message = format!(
            "a dependency is written as its plain type, and pravel shares it: write `{name}: {}`",
            display(&plain)
        );
        errors.push(ty, message);
    }
    // The ends have the span of the user's type. Otherwise rustc takes the field for one of a macro, and does not say that
    // it is never read.
    let (start, path) = (
        quote_spanned!(ty.span()=> ::),
        quote_spanned!(at(ty.span())=> std::sync::Arc),
    );
    let (open, end) = (quote_spanned!(ty.span()=> <), quote_spanned!(ty.span()=> >));
    Type::Verbatim(quote!(#start #path #open #plain #end))
}

/// Returns a type without the parentheses around it, as in `&(dyn Clock + Send)`.
fn unparenthesized(ty: &Type) -> &Type {
    match ungrouped(ty) {
        Type::Paren(inner) => unparenthesized(&inner.elem),
        ty => ty,
    }
}

/// Returns the class or the trait object that a type refers to: `Clock` for `&Clock`, and `dyn Clock` for `impl Clock`
/// and `Box<dyn Clock>`.
fn plain_type(ty: &Type) -> TokenStream {
    let ty = unparenthesized(ty);
    let is_pointer =
        type_name(ty).is_some_and(|name| name == "Arc" || name == "Box" || name == "Rc");
    match (ty, first_type_argument(ty)) {
        (Type::Reference(reference), _) => plain_type(&reference.elem),
        (Type::ImplTrait(ty), _) => {
            let bounds = &ty.bounds;
            quote!(dyn #bounds)
        }
        (_, Some(pointee)) if is_pointer => plain_type(pointee),
        _ => ty.to_token_stream(),
    }
}

/// Tells whether a type is that of a value such as a number or a text, which no module provides by accident. Someone
/// who does provide it writes `Arc<u16>`.
fn is_value(ty: &TokenStream) -> bool {
    match syn::parse2::<Type>(ty.clone()) {
        Ok(Type::Tuple(_) | Type::Array(_) | Type::Slice(_)) => true,
        Ok(ty) => type_name(&ty).is_some_and(|name| name == "str" || is_single_value(name)),
        Err(_) => false,
    }
}

/// Returns the name of a function that creates a class, `constructor` or `new`.
pub fn creator_name(item: &ImplItem) -> Option<Ident> {
    match item {
        ImplItem::Fn(new) if new.sig.ident == "new" => Some(new.sig.ident.clone()),
        _ => Declaration::read(item, false).map(|one| one.signature.ident),
    }
}

/// Tells whether a block has a constructor.
pub fn has_constructor(block: &ItemImpl) -> bool {
    let may_have_body = block.trait_.is_some() && may_have_body(block);
    let mut items = block.items.iter();
    items.any(|item| Declaration::read(item, may_have_body).is_some())
}

/// Tells whether a function `constructor` with a body is an ordinary one: next to `new`, and in a trait that is not of
/// pravel, which may have such a function.
fn may_have_body(block: &ItemImpl) -> bool {
    match &block.trait_ {
        Some((_, path, _)) => !takes_self(path),
        None => find_new(block).is_some(),
    }
}

/// Removes the constructor from a block, and returns the struct it declares and how that is created. The doc comment
/// of the block moves to the struct. Mistakes are reported; the struct then has a stand-in. With a return type there is
/// no struct, because the user has written it.
///
/// Returns `None` without a constructor, and fails when the block does not name a class that can be declared.
pub fn take_constructor(
    block: &mut ItemImpl,
    scope: Scope,
    errors: &mut Errors,
) -> Result<Option<(Option<ItemStruct>, Creation)>, ()> {
    let on_trait = block.trait_.as_ref().map(|(_, path, _)| takes_self(path));
    let may_have_body = may_have_body(block);
    let mut found = Vec::new();
    block.items.retain(|item| {
        let declaration = Declaration::read(item, may_have_body);
        let keep = declaration.is_none();
        found.extend(declaration);
        keep
    });
    let mut found = found.into_iter();
    let Some(constructor) = found.next() else {
        return Ok(None);
    };
    let mut own = Errors::default();
    let keyword = &constructor.signature.ident;
    for second in found {
        own.push(
            &second.signature.ident,
            "`constructor` is given twice. Remove one",
        );
    }
    if on_trait != Some(false)
        && let Some(new) = find_new(block)
    {
        let message = "`constructor` already creates the class. Remove it or `new`";
        own.push(&new.sig.ident, message);
    }
    if let ReturnType::Type(..) = &constructor.signature.output {
        if own.is_empty() {
            let message = if on_trait.is_some() {
                "`constructor` only lists the dependencies. Remove the return type, the body and the struct, or move \
                 it to an `impl` block of the class and rename it to `new`"
            } else {
                "`constructor` only lists the dependencies. Rename `constructor` to `new`, or remove the return type, \
                 the body and the struct"
            };
            own.push(&constructor.signature.output, message);
        }
        errors.extend(own);
        return Ok(Some((None, Creation::Invalid)));
    }
    if scope == Scope::Request {
        let message = "a request-scoped class needs the request: declare the struct and write `new` instead of \
                       `constructor`";
        own.push(keyword, message);
    }
    if let Some(token) = constructor.unexpected() {
        let message = "`constructor` only lists the dependencies: `fn constructor(auth: AuthService);`. For \
                       anything else, declare the struct and write `fn new(..) -> Self`";
        own.push(token, message);
    }
    for attribute in &constructor.attributes {
        if !attribute.path().is_ident("doc") {
            let message =
                "`constructor` takes no attributes. Put them on the `impl` block or on a parameter";
            own.push(attribute, message);
        }
    }

    let (generics, self_ty) = (&block.generics, ungrouped(&block.self_ty));
    let (_, arguments, _) = generics.split_for_impl();
    let name =
        type_name(self_ty).filter(|name| display(quote!(#name #arguments)) == display(self_ty));
    let Some(name) = name else {
        let message = "`constructor` declares the class here, so write its plain name and the type parameters of the \
                       block: `impl<T> Repository<T>`";
        let for_trait = if on_trait.is_some() {
            ". If only the trait has these parameters, put `constructor` in an `impl` block of the class"
        } else {
            ""
        };
        errors.push(self_ty, format!("{message}{for_trait}"));
        return Err(());
    };
    let fields = constructor.fields(&mut own);
    let span = at(name.span());
    let mut visibility = constructor.visibility.clone();
    match &mut visibility {
        Visibility::Inherited => visibility = parse_quote_spanned!(span=> pub),
        // Clippy asks to leave it out.
        Visibility::Restricted(only) if only.path.is_ident("self") => {
            visibility = Visibility::Inherited;
        }
        // The first token of the struct decides where rustc reports it.
        Visibility::Restricted(only) => only.pub_token.span = span,
        Visibility::Public(token) => token.span = span,
    }
    let conditions = &generics.where_clause;
    let docs = block.attrs.extract_if(.., |one| one.path().is_ident("doc"));
    let start = quote_spanned!(span=> #(#docs)* #visibility struct #name #generics #conditions);
    // Without braces, the name is a value too.
    let class = if fields.is_empty() {
        quote!(#start;)
    } else {
        quote!(#start { #(#fields),* })
    };
    let class = syn::parse2::<ItemStruct>(class).map_err(|error| errors.add(error))?;
    let creation = read_fields(&class, "`impl` block", &mut own);
    let creation = if own.is_empty() {
        creation
    } else {
        Creation::Invalid
    };
    errors.extend(own);
    Ok(Some((Some(class), creation)))
}
