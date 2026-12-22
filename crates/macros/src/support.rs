//! Helpers shared by all macros: error collection, spans and names.

use std::collections::HashSet;

use proc_macro2::{Delimiter, Group, Span, TokenStream, TokenTree};
use quote::{ToTokens, quote, quote_spanned};
use syn::{
    Attribute, Expr, GenericArgument, Ident, Meta, Path, PathArguments, Stmt, Token, Type,
    TypePath, ext::IdentExt, parse::ParseStream, punctuated::Punctuated, spanned::Spanned,
};

/// Collects the errors of one macro call, so that all of them are reported together.
#[derive(Default)]
pub struct Errors {
    combined: Option<syn::Error>,
}

impl Errors {
    /// Records an error that points at `tokens`.
    pub fn push(&mut self, tokens: impl ToTokens, message: impl std::fmt::Display) {
        self.add(syn::Error::new_spanned(tokens, message));
    }

    /// Records an existing error.
    pub fn add(&mut self, error: syn::Error) {
        match &mut self.combined {
            Some(combined) => combined.combine(error),
            None => self.combined = Some(error),
        }
    }

    /// Tells whether nothing was recorded.
    pub fn is_empty(&self) -> bool {
        self.combined.is_none()
    }

    /// Adds the errors of another collection.
    pub fn extend(&mut self, other: Self) {
        if let Some(error) = other.combined {
            self.add(error);
        }
    }

    /// Returns one `compile_error!` per recorded error, or nothing.
    pub fn to_compile_errors(&self) -> TokenStream {
        let combined = self.combined.as_ref();
        combined.map_or_else(TokenStream::new, syn::Error::to_compile_error)
    }
}

/// Returns the span for generated tokens that stand for the user's tokens at `span`.
///
/// Errors are shown at the user's tokens, but generated local variables stay invisible to user expressions.
pub fn at(span: Span) -> Span {
    Span::mixed_site().located_at(span)
}

/// Writes tokens without the spaces that `TokenStream` puts around punctuation, for messages and comparisons.
pub fn display(tokens: impl ToTokens) -> String {
    let spaced = tokens.to_token_stream().to_string();
    let mut text = String::with_capacity(spaced.len());
    for word in spaced.split(' ') {
        let glued = text.is_empty()
            || text.ends_with("::")
            || text.ends_with(['<', '(', '&', '[', '!', '\'', '.'])
            || word.starts_with(['>', ')', ',', ':', '<', '(', ']', '!', '.', ';']);
        if !glued {
            text.push(' ');
        }
        text.push_str(word);
    }
    text
}

/// Removes the invisible groups that `macro_rules!` puts around a `$t:ty` argument.
pub fn ungrouped(ty: &Type) -> &Type {
    match ty {
        Type::Group(group) => ungrouped(&group.elem),
        other => other,
    }
}

/// Returns `x` for the block `{ x }`, and any other expression unchanged.
///
/// Without it, rustc reports the braces as unnecessary in the user's code.
pub fn unbraced(expression: Expr) -> Expr {
    match expression {
        Expr::Block(mut block)
            if block.attrs.is_empty() && block.label.is_none() && block.block.stmts.len() == 1 =>
        {
            match block.block.stmts.pop() {
                Some(Stmt::Expr(inner, None)) => inner,
                other => {
                    block.block.stmts.extend(other);
                    Expr::Block(block)
                }
            }
        }
        other => other,
    }
}

/// Returns the path of a type that is a plain path, such as `cats::CatsService<T>`.
pub fn type_path(ty: &Type) -> Option<&Path> {
    match ungrouped(ty) {
        Type::Path(TypePath { qself: None, path }) => Some(path),
        _ => None,
    }
}

/// Returns the last name of a type path, `CatsService` for `cats::CatsService<T>`.
pub fn type_name(ty: &Type) -> Option<&Ident> {
    let segment = type_path(ty)?.segments.last()?;
    Some(&segment.ident)
}

/// Returns the first generic type argument of a type path, `T` for `Arc<T>`.
pub fn first_type_argument(ty: &Type) -> Option<&Type> {
    let segment = type_path(ty)?.segments.last()?;
    let PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return None;
    };
    arguments.args.iter().find_map(|argument| match argument {
        GenericArgument::Type(ty) => Some(ty),
        _ => None,
    })
}

/// Tells whether `ty` is written `PhantomData`, `std::marker::PhantomData` or `core::marker::PhantomData`.
pub fn is_phantom_data(ty: &Type) -> bool {
    let names = type_path(ty).map(|path| path.segments.iter().map(|one| one.ident.to_string()));
    let names: Vec<_> = names.into_iter().flatten().collect();
    let names: Vec<_> = names.iter().map(String::as_str).collect();
    matches!(
        names.as_slice(),
        ["PhantomData"] | ["std" | "core", "marker", "PhantomData"]
    )
}

/// Tells whether `ty` is written `Self` or has the same name as `self_ty`.
pub fn is_self(ty: &Type, self_ty: &Type) -> bool {
    type_name(ty).is_some_and(|name| name == "Self" || Some(name) == type_name(self_ty))
}

/// Returns the identifier `__pravel_<name>`. User code has no such names, not even constants or lowercase structs,
/// which would otherwise change the meaning of a generated pattern.
pub fn generated(name: impl std::fmt::Display, span: Span) -> Ident {
    Ident::new(&format!("__pravel_{name}"), at(span))
}

/// Hands out readable generated names that do not repeat.
#[derive(Default)]
pub struct Names {
    used: HashSet<String>,
}

impl Names {
    /// Creates a set in which some names are already taken.
    pub fn with_reserved(reserved: &[&str]) -> Self {
        let used = reserved.iter().map(|&name| name.to_owned()).collect();
        Self { used }
    }

    /// Returns a new name made from the last segment of `ty`, such as `__pravel_cats_service`.
    pub fn of_type(&mut self, ty: &Type) -> Ident {
        let name = match ungrouped(ty) {
            Type::TraitObject(object) => object.bounds.iter().find_map(|bound| match bound {
                syn::TypeParamBound::Trait(bound) => bound.path.segments.last(),
                _ => None,
            }),
            other => type_path(other).and_then(|path| path.segments.last()),
        };
        let name = name.map_or_else(|| "provider".to_owned(), |name| snake_case(&name.ident));
        self.unique(&name, ty.span())
    }

    /// Returns the name `<name>_<suffix>` for something that belongs to `name`, which this set returned.
    pub fn with_suffix(&mut self, name: &Ident, suffix: &str) -> Ident {
        let base = name.to_string();
        let base = base.trim_start_matches("__pravel_");
        self.unique(&format!("{base}_{suffix}"), name.span())
    }

    /// Returns the name `__pravel_<name>`. A repeated name gets `_2`, `_3` and so on.
    pub fn unique(&mut self, name: &str, span: Span) -> Ident {
        let mut candidate = name.to_owned();
        let mut number = 2_usize;
        while !self.used.insert(candidate.clone()) {
            candidate = format!("{name}_{number}");
            number += 1;
        }
        generated(candidate, span)
    }
}

/// Converts `CatsService` to `cats_service` and `HTTPClient` to `http_client`.
fn snake_case(name: &Ident) -> String {
    let name = name.unraw().to_string();
    let mut snake = String::with_capacity(name.len() + 4);
    let mut previous = '_';
    let mut rest = name.chars().peekable();
    while let Some(c) = rest.next() {
        let starts_word = c.is_uppercase()
            && previous != '_'
            && (!previous.is_uppercase() || rest.peek().is_some_and(|next| next.is_lowercase()));
        if starts_word {
            snake.push('_');
        }
        snake.extend(c.to_lowercase());
        previous = c;
    }
    snake
}

/// Tells whether an attribute is written `name` or `pravel::name`.
pub fn is_attribute(attribute: &Attribute, name: &str) -> bool {
    let path = attribute.path();
    path.is_ident(name)
        || (path.segments.len() == 2
            && path
                .segments
                .first()
                .is_some_and(|first| first.ident == "pravel")
            && path.segments.last().is_some_and(|last| last.ident == name))
}

/// Removes the attributes called `name` and reports each of them.
pub fn take_attribute(
    attributes: &mut Vec<Attribute>,
    name: &str,
    message: &str,
    errors: &mut Errors,
) {
    attributes.retain(|attribute| {
        let is_wanted = is_attribute(attribute, name);
        if is_wanted {
            errors.push(attribute, message);
        }
        !is_wanted
    });
}

/// Returns the attributes of a user's item that generated code about it needs too: `#[cfg]`, `#[allow]`, and
/// `#[expect]` as an `#[allow]`, because the generated code may not cause the expected warning. A `#[deprecated]` item
/// gives `#[allow(deprecated)]`: only its users are warned. A `#[cfg_attr]` keeps its condition.
pub fn carried_attributes(attributes: &[Attribute]) -> Vec<TokenStream> {
    let carried = attributes.iter().filter_map(|attribute| {
        let span = at(attribute.span());
        let meta = carried_meta(&attribute.meta, span)?;
        Some(quote_spanned!(span=> #[#meta]))
    });
    carried.collect()
}

/// Returns what [`carried_attributes`] writes between the brackets for one attribute.
fn carried_meta(meta: &Meta, span: Span) -> Option<TokenStream> {
    let path = meta.path();
    if path.is_ident("cfg") || path.is_ident("allow") {
        Some(meta.to_token_stream())
    } else if path.is_ident("expect") {
        let lints = &meta.require_list().ok()?.tokens;
        Some(quote_spanned!(span=> allow(#lints)))
    } else if path.is_ident("deprecated") {
        Some(quote_spanned!(span=> allow(deprecated)))
    } else {
        let (condition, metas) = read_cfg_attr(meta)?;
        let carried = metas.iter().filter_map(|meta| carried_meta(meta, span));
        let carried: Vec<_> = carried.collect();
        (!carried.is_empty()).then(|| quote_spanned!(span=> cfg_attr(#condition, #(#carried),*)))
    }
}

/// Returns the condition and the attributes of a `#[cfg_attr(condition, ..)]`, or `None` for another attribute.
pub fn read_cfg_attr(meta: &Meta) -> Option<(TokenStream, Vec<Meta>)> {
    if !meta.path().is_ident("cfg_attr") {
        return None;
    }
    let parser = |input: ParseStream| {
        let mut condition = TokenStream::new();
        while !input.peek(Token![,]) {
            condition.extend([input.parse::<TokenTree>()?]);
        }
        input.parse::<Token![,]>()?;
        let metas = Punctuated::<Meta, Token![,]>::parse_terminated(input)?;
        Ok((condition, metas.into_iter().collect()))
    };
    meta.require_list().ok()?.parse_args_with(parser).ok()
}

/// Puts the carried attributes of the user's item on every item of an expansion.
pub fn with_attributes(attributes: &[Attribute], items: TokenStream) -> TokenStream {
    let carried = carried_attributes(attributes);
    if carried.is_empty() {
        return items;
    }
    let Ok(file) = syn::parse2::<syn::File>(items.clone()) else {
        return items;
    };
    let items = file.items.into_iter();
    items.map(|item| quote!(#(#carried)* #item)).collect()
}

/// Reports every `#[cfg]` in `attributes`, which stand on `place`, where generated code cannot follow them. `item` is
/// what the user can write twice instead. Tells whether there is none.
pub fn reject_cfg(attributes: &[Attribute], place: &str, item: &str, errors: &mut Errors) -> bool {
    let mut is_valid = true;
    for attribute in attributes.iter().filter(|one| holds_cfg(&one.meta)) {
        let message = format!(
            "`#[cfg]` is not supported on {place}. Write the {item} twice, each under its own `#[cfg]`"
        );
        errors.push(attribute, message);
        is_valid = false;
    }
    is_valid
}

/// Tells whether an attribute is a `#[cfg]`, or a `#[cfg_attr]` with one inside.
fn holds_cfg(meta: &Meta) -> bool {
    meta.path().is_ident("cfg")
        || read_cfg_attr(meta).is_some_and(|(_, metas)| metas.iter().any(holds_cfg))
}

/// Tells whether a word stands anywhere in tokens.
pub fn contains_word(tokens: TokenStream, word: &str) -> bool {
    tokens.into_iter().any(|token| match token {
        TokenTree::Group(group) => contains_word(group.stream(), word),
        TokenTree::Ident(found) => found == word,
        _ => false,
    })
}

/// Returns a tuple type, pattern or expression: `()`, `(a,)` or `(a, b)`. `span` is the place of the parentheses.
pub fn tuple<T: ToTokens>(items: impl IntoIterator<Item = T>, span: Span) -> TokenStream {
    let mut items = items.into_iter().peekable();
    let first = items.next();
    let content = match (first, items.peek()) {
        (Some(only), None) => quote!(#only,),
        (first, _) => quote!(#first #(, #items)*),
    };
    let mut group = Group::new(Delimiter::Parenthesis, content);
    group.set_span(span);
    group.into_token_stream()
}

/// Helpers for the unit tests of all macros.
#[cfg(test)]
pub mod testing {
    use proc_macro2::{TokenStream, TokenTree};

    /// Returns the messages of all `compile_error!` calls in an expansion.
    pub fn messages(expansion: TokenStream) -> Vec<String> {
        let mut messages = Vec::new();
        let mut follows_name = false;
        for token in expansion {
            match token {
                TokenTree::Group(group) => {
                    if follows_name {
                        let text: syn::LitStr = syn::parse2(group.stream()).unwrap();
                        messages.push(text.value());
                        follows_name = false;
                    } else {
                        messages.extend(self::messages(group.stream()));
                    }
                }
                TokenTree::Ident(ident) => follows_name = ident == "compile_error",
                _ => {}
            }
        }
        messages
    }

    /// Asserts that `expansion` contains `part`, whatever the spaces.
    #[track_caller]
    pub fn assert_contains(expansion: &TokenStream, part: TokenStream) {
        let (expansion, part) = (expansion.to_string(), part.to_string());
        // `>>` is written `> >` when the tokens were parsed in between.
        let expansion = expansion.replace(' ', "");
        let part = part.replace(' ', "");
        assert!(expansion.contains(&part), "{part}\nis not in\n{expansion}");
    }

    /// Asserts that every input gives exactly one error, which starts with the given text.
    #[track_caller]
    pub fn assert_errors<const N: usize>(cases: [(TokenStream, &str); N]) {
        for (expansion, expected) in cases {
            let messages = messages(expansion);
            assert!(
                matches!(messages.as_slice(), [only] if only.starts_with(expected)),
                "expected `{expected}`, found {messages:?}"
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use quote::quote;
    use syn::parse_quote;

    use super::*;

    /// Names follow Rust conventions, whatever the capitals of the type.
    #[test]
    fn snake_case_names() {
        for (name, expected) in [
            ("CatsService", "cats_service"),
            ("HTTPClient", "http_client"),
            ("Db", "db"),
            ("X", "x"),
            ("Sha256Hash", "sha256_hash"),
            ("already_snake", "already_snake"),
            ("r#Type", "type"),
        ] {
            let name = syn::parse_str(name).unwrap();
            assert_eq!(snake_case(&name), expected);
        }
    }

    /// Repeated names are numbered and unnamed types get a neutral name.
    #[test]
    fn unique_names() {
        let mut names = Names::default();
        let types: [(Type, &str); 6] = [
            (parse_quote!(Repository<Cat>), "__pravel_repository"),
            (parse_quote!(cats::Repository<Dog>), "__pravel_repository_2"),
            (parse_quote!(dyn Clock), "__pravel_clock"),
            (parse_quote!(dyn time::Clock + Send), "__pravel_clock_2"),
            (parse_quote!(Type), "__pravel_type"),
            (parse_quote!((u8, u8)), "__pravel_provider"),
        ];
        for (ty, expected) in types {
            assert_eq!(names.of_type(&ty), expected);
        }
    }

    /// Messages show types the way they are written.
    #[test]
    fn displayed_tokens() {
        for (tokens, expected) in [
            (quote!(Arc<Database>), "Arc<Database>"),
            (quote!(a::B<C, D>), "a::B<C, D>"),
            (quote!(dyn Clock + Send), "dyn Clock + Send"),
            (quote!(&str), "&str"),
            (quote!(id: i64), "id: i64"),
        ] {
            assert_eq!(display(tokens), expected);
        }
    }

    /// Only a block that is one plain expression loses its braces.
    #[test]
    fn unbraced_expressions() {
        let constant: Expr = parse_quote!({ GUARD });
        assert_eq!(display(unbraced(constant)), "GUARD");
        for kept in [
            quote!({
                f();
                GUARD
            }),
            quote!({
                f();
            }),
            quote!(f(1)),
        ] {
            let expression: Expr = parse_quote!(#kept);
            assert_eq!(display(unbraced(expression)), display(kept));
        }
    }
}
