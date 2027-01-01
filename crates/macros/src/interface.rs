//! `#[interface]`: the derives of serde for plain data, and what its words and the attributes of its fields become.

use proc_macro2::TokenStream;
use quote::{ToTokens, quote, quote_spanned};
use syn::{
    Attribute, Data, DeriveInput, Expr, ExprLit, Field, Fields, Item, Lit, LitStr, Meta,
    MetaNameValue, Path, Token, ext::IdentExt, parse::Parser, parse_quote, parse_quote_spanned,
    punctuated::Punctuated, spanned::Spanned,
};

use crate::{
    injectable::item_name,
    support::{
        Errors, Names, arguments_of, at, carried_attributes, contains_word, display, parse_item,
        read_cfg_attr, with_attributes,
    },
};

/// The error for a word that the macro does not take.
const USAGE: &str = "`#[interface]` takes `request` or `response`, `camel_case`, `snake_case` or `lowercase`, and \
                     `forbid_non_whitelisted`";

/// The words for a case, each with the name that serde gives it.
const CASES: [(&str, &str); 3] = [
    ("camel_case", "camelCase"),
    ("snake_case", "snake_case"),
    ("lowercase", "lowercase"),
];

/// The attributes of a field. A variant takes the first one only.
const ATTRIBUTES: [&str; 4] = ["expose", "exclude", "default", "flatten"];

/// Replaces the attributes of fields and variants by those of serde.
struct Translator {
    /// Whether the type is read from JSON.
    reads: bool,
    /// Whether the type is written to JSON.
    writes: bool,
    forbids_unknown: bool,
    has_schema: bool,
    /// The type as the owner of a function: `Page::<T>`.
    owner: TokenStream,
    /// One function for each `#[default(value)]`.
    defaults: TokenStream,
    names: Names,
    errors: Errors,
}

/// Expands `#[interface]`.
pub fn expand(arguments: TokenStream, item: TokenStream) -> TokenStream {
    let mut errors = Errors::default();
    let mut class = match syn::parse2::<DeriveInput>(item.clone()) {
        Ok(class) if !matches!(class.data, Data::Union(_)) => class,
        _ => return reject_item(item, errors),
    };
    let serde = quote!(::pravel::__private::serde);
    let own_path = |one: &Attribute| {
        one.path().is_ident("serde") && contains_word(one.meta.to_token_stream(), "crate")
    };
    let path = (!class.attrs.iter().any(own_path)).then(|| {
        let path = display(&serde);
        quote!(crate = #path)
    });
    let mut keys: Vec<_> = path.into_iter().collect();
    let (words, schemars) = read_words(arguments, &mut keys, &mut errors);
    let has = |name: &str| words.iter().any(|(word, _)| word == name);
    let forbids = words
        .iter()
        .find(|(word, _)| word == "forbid_non_whitelisted");
    let (mut reads, mut writes) = (has("request"), has("response"));
    if reads == writes {
        (reads, writes) = (true, true);
    }
    if let Some((_, word)) = forbids {
        if reads {
            keys.push(quote!(deny_unknown_fields));
        } else {
            let message = "this type is never read: remove `forbid_non_whitelisted`";
            errors.push(word, message);
        }
    }

    let derived = derived_traits(&class.attrs);
    let mut derives = Vec::new();
    for (is_wanted, name) in [(&mut writes, "Serialize"), (&mut reads, "Deserialize")] {
        if derived.iter().any(|one| one == name) {
            *is_wanted = true;
        } else if *is_wanted {
            let name = syn::Ident::new(name, proc_macro2::Span::call_site());
            derives.push(quote!(#serde::#name));
        }
    }
    let schema = schemars.as_ref().map(|schemars| {
        derives.push(quote!(#schemars::JsonSchema));
        let path = display(schemars);
        quote!(#[schemars(crate = #path)])
    });

    let (parameters, arguments, conditions) = class.generics.split_for_impl();
    let (name, turbofish) = (&class.ident, arguments.as_turbofish());
    let mut translator = Translator {
        reads,
        writes,
        forbids_unknown: forbids.is_some() && reads,
        has_schema: schema.is_some(),
        owner: quote!(#name #turbofish),
        defaults: TokenStream::new(),
        names: Names::default(),
        errors,
    };
    match &mut class.data {
        Data::Struct(data) => translator.translate_fields(&mut data.fields, &[]),
        Data::Enum(data) => {
            for variant in &mut data.variants {
                translator.translate(&mut variant.attrs, None);
                let carried = carried_attributes(&variant.attrs);
                translator.translate_fields(&mut variant.fields, &carried);
            }
        }
        // Reported above.
        Data::Union(_) => {}
    }
    let functions = translator.defaults;
    let functions = (!functions.is_empty()).then(|| {
        let functions = quote!(impl #parameters #name #arguments #conditions { #functions });
        with_attributes(&class.attrs, functions)
    });
    let mut keys = (!keys.is_empty()).then(|| parse_quote!(#[serde(#(#keys),*)]));
    if derives.is_empty() {
        // The compiler wants an attribute below the derive that knows it, which is one of the user here.
        class.attrs.extend(keys.take());
    }
    let derives = (!derives.is_empty()).then(|| quote!(#[derive(#(#derives),*)]));
    let errors = translator.errors.to_compile_errors();
    quote!(#derives #keys #schema #class #functions #errors)
}

/// Returns an item that is no data, with an error.
fn reject_item(item: TokenStream, mut errors: Errors) -> TokenStream {
    let item = match parse_item(item, &mut errors) {
        Ok(item) => item,
        Err(expansion) => return expansion,
    };
    if let Item::Trait(service) = &item {
        let name = &service.ident;
        let message = format!(
            "a trait is the interface of a service and needs no attribute: remove `#[interface]`, and provide it with \
             `{{ provide: dyn {name}, use_class: System{name} }}`"
        );
        errors.push(name, message);
    } else {
        errors.push(
            item_name(&item),
            "`#[interface]` goes on a struct or an enum",
        );
    }
    let errors = errors.to_compile_errors();
    quote!(#item #errors)
}

/// Lists the names of the traits in the `#[derive(..)]` below the macro that can be those of serde.
fn derived_traits(attributes: &[Attribute]) -> Vec<String> {
    let derives = attributes
        .iter()
        .filter(|one| one.path().is_ident("derive"));
    let paths = derives.flat_map(|one| {
        let paths = one.parse_args_with(Punctuated::<Path, Token![,]>::parse_terminated);
        paths.unwrap_or_default()
    });
    let paths = paths.filter(can_be_of_serde);
    let names = paths.filter_map(|path| path.segments.last().map(|last| last.ident.to_string()));
    names.collect()
}

/// Tells whether the path of a derive can lead to serde: other crates, such as rkyv, have a `Serialize` too.
fn can_be_of_serde(path: &Path) -> bool {
    let first = path.segments.first().map(|first| first.ident.to_string());
    path.segments.len() == 1
        || matches!(first.as_deref(), Some("serde" | "serde_derive" | "pravel"))
}

/// Reads the words in the brackets, and adds the case to the `keys` of serde. Returns the words, and the path in
/// `schemars = path`, which the macros of other crates write. A wrong word is reported and left out.
fn read_words(
    arguments: TokenStream,
    keys: &mut Vec<TokenStream>,
    errors: &mut Errors,
) -> (Vec<(String, Meta)>, Option<Expr>) {
    let (mut words, mut schemars) = (Vec::<(String, Meta)>::new(), None);
    let mut has_case = false;
    let parser = Punctuated::<Meta, Token![,]>::parse_terminated;
    let read = parser.parse2(arguments).map_err(|error| {
        errors.add(syn::Error::new(error.span(), USAGE));
    });
    for word in read.unwrap_or_default() {
        match word {
            Meta::NameValue(pair) if pair.path.is_ident("schemars") => {
                schemars = Some(pair.value);
                continue;
            }
            _ => {}
        }
        let name = display(&word);
        let case = CASES.iter().find(|(case, _)| *case == name);
        let is_known = case.is_some()
            || matches!(
                name.as_str(),
                "request" | "response" | "forbid_non_whitelisted"
            );
        if !is_known || words.iter().any(|(known, _)| *known == name) {
            errors.push(word, USAGE);
            continue;
        }
        if let Some((_, case)) = case {
            if std::mem::replace(&mut has_case, true) {
                errors.push(word, format!("a type has one case: remove `{name}`"));
                continue;
            }
            keys.push(quote!(rename_all = #case));
        }
        words.push((name, word));
    }
    (words, schemars)
}

impl Translator {
    /// Translates the attributes of each field. `carried` are the attributes of the variant that generated code needs.
    fn translate_fields(&mut self, fields: &mut Fields, carried: &[TokenStream]) {
        for (index, field) in fields.iter_mut().enumerate() {
            let mut attributes = std::mem::take(&mut field.attrs);
            let carried = [carried, &carried_attributes(&attributes)].concat();
            self.translate(&mut attributes, Some((index, field, &carried)));
            field.attrs = attributes;
        }
    }

    /// Replaces the attributes of a field, which has a position and the attributes that generated code about it needs,
    /// or of a variant without `field`. A wrong one is reported and removed.
    fn translate(
        &mut self,
        attributes: &mut Vec<Attribute>,
        field: Option<(usize, &Field, &[TokenStream])>,
    ) {
        // `#[default]` on a variant belongs to `#[derive(Default)]`.
        let (place, count) = field.map_or(("variant", 1), |_| ("field", ATTRIBUTES.len()));
        let find = |path: &Path| {
            let mut known = ATTRIBUTES.into_iter().take(count);
            known.find(|name| path.is_ident(name))
        };
        let mut seen = Vec::new();
        for attribute in std::mem::take(attributes) {
            if let Some((name, inner)) = find_conditional(&attribute.meta, &find) {
                let message = format!(
                    "`#[{name}]` cannot be inside `#[cfg_attr]`: write the {place} twice, each under its own \
                     `#[cfg]`, or derive the traits of serde by hand"
                );
                self.errors.push(inner, message);
                continue;
            }
            let Some(name) = find(attribute.path()) else {
                attributes.push(attribute);
                continue;
            };
            if seen.contains(&name) {
                let message = format!("`#[{name}]` is written twice");
                self.errors.push(attribute, message);
                continue;
            }
            seen.push(name);
            let key = match (name, field) {
                ("expose", _) => read_name(&attribute),
                ("default", Some(field)) => self.read_default(&attribute, field),
                _ => self.read_word(name, &attribute),
            };
            let span = at(attribute.span());
            match key {
                Ok(key) => attributes.push(parse_quote_spanned!(span=> #[serde(#key)])),
                Err(error) => {
                    self.errors.add(error);
                    continue;
                }
            }
            if name == "exclude" && self.has_schema && !self.reads {
                attributes.push(parse_quote!(#[schemars(skip)]));
            }
        }
    }

    /// Reads `#[exclude]` or `#[flatten]`. Fails when it cannot work.
    fn read_word(&mut self, name: &str, attribute: &Attribute) -> syn::Result<TokenStream> {
        if let Some(arguments) = arguments_of(&attribute.meta) {
            let message = format!("`#[{name}]` takes no arguments");
            return Err(syn::Error::new_spanned(arguments, message));
        }
        let span = at(attribute.span());
        if name == "flatten" {
            if self.forbids_unknown {
                let message = "`forbid_non_whitelisted` does not work with `#[flatten]`: the outer type does not know \
                               the fields of the inner one";
                self.errors.push(attribute, message);
            }
            return Ok(quote_spanned!(span=> flatten));
        }
        if !self.writes {
            let message = "this type is never written: remove `#[exclude]`, or leave the field out";
            return Err(syn::Error::new_spanned(attribute, message));
        }
        Ok(quote_spanned!(span=> skip_serializing))
    }

    /// Reads `#[default]` or `#[default(value)]`, and writes the function that returns the value. Fails when it cannot
    /// work.
    fn read_default(
        &mut self,
        attribute: &Attribute,
        (index, field, carried): (usize, &Field, &[TokenStream]),
    ) -> syn::Result<TokenStream> {
        if !self.reads {
            let message = "this type is never read: remove `#[default]`";
            return Err(syn::Error::new_spanned(attribute, message));
        }
        let span = at(attribute.span());
        if matches!(attribute.meta, Meta::Path(_)) {
            return Ok(quote_spanned!(span=> default));
        }
        let mut value: Expr = attribute.parse_args()?;
        let place = at(value.span());
        if matches!(
            &value,
            Expr::Lit(ExprLit {
                lit: Lit::Str(_),
                ..
            })
        ) {
            value = parse_quote_spanned!(place=> ::std::convert::Into::into(#value));
        }
        let (name, ty) = (field.ident.as_ref(), &field.ty);
        let name = name.map_or_else(|| index.to_string(), |name| name.unraw().to_string());
        let function = self.names.unique(&format!("default_{name}"), place);
        let doc = format!("Returns the value of `{name}` when the JSON lacks it.");
        self.defaults.extend(quote_spanned! {place=>
            #(#carried)*
            #[doc = #doc]
            fn #function() -> #ty { #value }
        });
        let owner = &self.owner;
        let path = LitStr::new(&display(quote!(#owner::#function)), span);
        Ok(quote_spanned!(span=> default = #path))
    }
}

/// Reads `#[expose(name = "..")]`. Fails for anything else.
fn read_name(attribute: &Attribute) -> syn::Result<TokenStream> {
    if let Ok(MetaNameValue { path, value, .. }) = attribute.parse_args()
        && path.is_ident("name")
        && matches!(
            &value,
            Expr::Lit(ExprLit {
                lit: Lit::Str(_),
                ..
            })
        )
    {
        return Ok(quote_spanned!(at(attribute.span())=> rename = #value));
    }
    let message = "`#[expose]` takes the name in the JSON: `#[expose(name = \"firstName\")]`. A field is written \
                   without it";
    Err(syn::Error::new_spanned(attribute, message))
}

/// Returns the first attribute inside a `#[cfg_attr]` that `find` knows, with its name, also in one that holds another.
fn find_conditional(
    meta: &Meta,
    find: &impl Fn(&Path) -> Option<&'static str>,
) -> Option<(&'static str, Meta)> {
    let (_, metas) = read_cfg_attr(meta)?;
    metas.into_iter().find_map(|meta| match find(meta.path()) {
        Some(name) => Some((name, meta)),
        None => find_conditional(&meta, find),
    })
}
