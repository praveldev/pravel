//! Reads and checks the arguments of `#[module]`.

use proc_macro2::TokenStream;
use quote::ToTokens;
use syn::{
    Attribute, Fields, Ident, Item, ItemStruct, Lit, Token, Type, bracketed,
    ext::IdentExt,
    parse::{ParseStream, Parser},
};

use super::{
    generics::check_generics,
    middleware::{Binding, parse_bindings},
    provider::{Provider, Token as ProviderToken, parse_providers},
};
use crate::support::{Errors, display};

/// Largest number of imports, the size of the tuples `pravel-core` supports.
const MAX_IMPORTS: usize = 16;

/// The keys of `#[module]`, for error messages.
const KEYS: &str = "`imports`, `controllers`, `providers`, `exports` or `middleware`";

/// The arguments of `#[module]`.
#[derive(Default)]
pub struct Lists {
    /// The key `imports`, for errors about the list as a whole.
    pub imports_key: Option<Ident>,
    pub imports: Vec<Type>,
    pub controllers: Vec<Type>,
    pub providers: Vec<Provider>,
    pub exports: Vec<Type>,
    pub middleware: Vec<Binding>,
}

/// Returns the struct when it can be a module, and reports why it cannot otherwise.
pub fn check_struct<'a>(item: &'a Item, errors: &mut Errors) -> Option<&'a ItemStruct> {
    const MESSAGE: &str = "`#[module]` needs a struct that is empty or has named fields";
    let offending = match item {
        Item::Struct(class) => {
            let is_valid = check_generics(&class.generics, errors);
            match &class.fields {
                Fields::Unnamed(fields) => fields.to_token_stream(),
                Fields::Named(_) | Fields::Unit => return is_valid.then_some(class),
            }
        }
        Item::Enum(item) => item.enum_token.to_token_stream(),
        Item::Impl(item) => item.impl_token.to_token_stream(),
        other => crate::injectable::item_name(other),
    };
    errors.push(offending, MESSAGE);
    None
}

/// Reads the lists. Invalid entries are reported and left out.
pub fn parse_lists(arguments: TokenStream, errors: &mut Errors) -> Lists {
    let mut lists = Lists::default();
    let parser = |input: ParseStream| {
        parse_keys(input, &mut lists, errors)?;
        Ok(())
    };
    if let Err(error) = parser.parse2(arguments) {
        errors.add(error);
    }
    check_lists(&mut lists, errors);
    lists
}

/// Reads `key = [..]` pairs. Fails when the rest of the input cannot be read.
fn parse_keys(input: ParseStream, lists: &mut Lists, errors: &mut Errors) -> syn::Result<()> {
    let mut seen: Vec<Ident> = Vec::new();
    while !input.is_empty() {
        reject_attributes(input, errors)?;
        let key = input.call(Ident::parse_any)?;
        if input.peek(Token![:]) && !input.peek(Token![::]) {
            let colon: Token![:] = input.parse()?;
            errors.push(
                colon,
                format!("write `{key} = [..]`, with `=` instead of `:`"),
            );
        } else {
            input.parse::<Token![=]>()?;
        }
        let content;
        bracketed!(content in input);
        if seen.contains(&key) {
            errors.push(
                &key,
                format!("`{key}` is given twice. Put all entries in one list"),
            );
            content.parse::<TokenStream>()?;
        } else {
            match key.to_string().as_str() {
                "imports" => {
                    lists.imports =
                        parse_classes(&content, ("imports", "modules", "CatsModule"), errors)?;
                    lists.imports_key = Some(key.clone());
                }
                "controllers" => {
                    lists.controllers = parse_classes(
                        &content,
                        ("controllers", "controllers", "CatsController"),
                        errors,
                    )?;
                }
                "exports" => lists.exports = parse_types(&content, errors)?,
                "providers" => lists.providers = parse_providers(&content, errors)?,
                "middleware" => lists.middleware = parse_bindings(&content, errors)?,
                _ => {
                    errors.push(&key, format!("unknown key `{key}`; expected {KEYS}"));
                    content.parse::<TokenStream>()?;
                }
            }
            seen.push(key);
        }
        if !input.is_empty() {
            input.parse::<Token![,]>()?;
        }
    }
    Ok(())
}

/// Reports the attributes in front of a list or an entry. Fails when they cannot be read.
pub fn reject_attributes(input: ParseStream, errors: &mut Errors) -> syn::Result<()> {
    for attribute in input.call(Attribute::parse_outer)? {
        let name = display(attribute.path());
        let message = match name.as_str() {
            "doc" => {
                "a doc comment is not supported inside `#[module]`. Write it with `//`".to_owned()
            }
            "cfg" | "cfg_attr" => format!(
                "`#[{name}]` is not supported inside `#[module]`. For a conditional entry, write the module twice, \
                 each under its own `#[cfg]`"
            ),
            _ => format!("`#[{name}]` is not supported inside `#[module]`. Remove it"),
        };
        errors.push(&attribute, message);
    }
    Ok(())
}

/// Reads the type of a provider. Fails with an explanation when a literal stands there.
pub fn parse_type(input: ParseStream) -> syn::Result<Type> {
    parse_type_of(input, |literal| {
        format!(
            "a token is a type, and `{literal}` is a value. Declare a type for it, such as \
             `struct Config(String);`, and write `Config`"
        )
    })
}

/// Reads a type. Fails with the message that `explain` makes from a literal when one stands there.
fn parse_type_of(input: ParseStream, explain: impl Fn(&str) -> String) -> syn::Result<Type> {
    if input.peek(Lit) {
        let literal: Lit = input.parse()?;
        let message = explain(&display(&literal));
        return Err(syn::Error::new_spanned(literal, message));
    }
    input.parse()
}

/// Reads a list of provider types. An entry that is not a type is reported, and ends the list.
pub fn parse_types(input: ParseStream, errors: &mut Errors) -> syn::Result<Vec<Type>> {
    parse_list(input, parse_type, errors)
}

/// Reads the list `key`, whose entries are the types of `kind`, such as `example`.
fn parse_classes(
    input: ParseStream,
    (key, kind, example): (&str, &str, &str),
    errors: &mut Errors,
) -> syn::Result<Vec<Type>> {
    let explain = |literal: &str| {
        format!(
            "`{key}` lists the types of {kind}, and `{literal}` is a value. Write a type, such as `{example}`"
        )
    };
    parse_list(input, |input| parse_type_of(input, explain), errors)
}

/// Reads a list of types with `parse`. An entry that is not a type is reported, and ends the list.
fn parse_list(
    input: ParseStream,
    parse: impl Fn(ParseStream) -> syn::Result<Type>,
    errors: &mut Errors,
) -> syn::Result<Vec<Type>> {
    let mut types = Vec::new();
    while !input.is_empty() {
        reject_attributes(input, errors)?;
        if input.peek(syn::token::Brace) {
            let entry: proc_macro2::Group = input.parse()?;
            errors.push(
                entry,
                "only `providers` takes `{ provide: .. }` entries. Write a type here",
            );
        } else {
            match parse(input) {
                Ok(ty) => types.push(ty),
                Err(error) => {
                    errors.add(error);
                    input.parse::<TokenStream>()?;
                    break;
                }
            }
        }
        if !input.is_empty() {
            input.parse::<Token![,]>()?;
        }
    }
    Ok(types)
}

/// Reports entries that are repeated, misplaced or too many, and removes them.
fn check_lists(lists: &mut Lists, errors: &mut Errors) {
    remove_repeated(&mut lists.imports, |ty| Some(ty.clone()), errors);
    remove_repeated(&mut lists.controllers, |ty| Some(ty.clone()), errors);
    remove_repeated(&mut lists.exports, |ty| Some(ty.clone()), errors);
    let token = |provider: &Provider| match &provider.token {
        ProviderToken::Type(ty) => Some((**ty).clone()),
        ProviderToken::App(..) => None,
    };
    remove_repeated(&mut lists.providers, token, errors);

    let imports: Vec<_> = lists.imports.iter().map(display).collect();
    lists.exports.retain(|entry| {
        let name = display(entry);
        let is_module = imports.contains(&name);
        if is_module {
            errors.push(
                entry,
                format!(
                    "`{name}` is an imported module. Export the providers instead, for example `exports = [Database]`"
                ),
            );
        }
        !is_module
    });
    if let Some(entry) = lists.imports.get(MAX_IMPORTS) {
        errors.push(
            entry,
            "a module can import at most 16 modules. Group some of them in another module",
        );
    }
    lists.imports.truncate(MAX_IMPORTS);
}

/// Reports and removes every entry whose type was already in the list. `None` is never a repetition.
fn remove_repeated<T>(
    entries: &mut Vec<T>,
    type_of: impl Fn(&T) -> Option<Type>,
    errors: &mut Errors,
) {
    let mut seen = Vec::new();
    entries.retain(|entry| {
        let Some(ty) = type_of(entry) else {
            return true;
        };
        let name = display(&ty);
        if seen.contains(&name) {
            errors.push(&ty, format!("`{name}` is listed twice. Remove one"));
            return false;
        }
        seen.push(name);
        true
    });
}
