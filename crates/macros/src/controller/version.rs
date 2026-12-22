//! The arguments of `#[controller]` and `#[version]`: which versions a controller or a route answers.

use proc_macro2::TokenStream;
use quote::quote_spanned;
use syn::{
    Expr, ExprLit, Lit, Token,
    parse::{Parse, ParseStream},
    punctuated::Punctuated,
    spanned::Spanned,
};

use super::attributes::Inert;
use crate::support::{Errors, at, display, unbraced};

/// The versions of a controller or a route.
pub struct Version {
    /// Every version as written, except `VERSION_NEUTRAL` inside a list.
    versions: Vec<Expr>,
    /// `VERSION_NEUTRAL`, when a list contains it.
    neutral: Option<Expr>,
    /// Whether it was written as a list.
    is_list: bool,
}

impl Version {
    /// Reads the versions `written`. `example` is a valid form for the error about a number. Returns `None` after
    /// reporting one.
    fn new(written: Expr, example: &str, errors: &mut Errors) -> Option<Self> {
        let (entries, is_list) = match written {
            Expr::Array(array) => (array.elems.into_iter().map(unbraced).collect(), true),
            other => (vec![other], false),
        };
        let mut version = Self {
            versions: Vec::new(),
            neutral: None,
            is_list,
        };
        let mut is_valid = true;
        for entry in entries {
            if let Expr::Lit(ExprLit {
                lit: Lit::Int(_) | Lit::Float(_),
                ..
            }) = &entry
            {
                errors.push(&entry, format!("a version is a string: `{example}`"));
                is_valid = false;
            } else if is_list && is_neutral(&entry) {
                version.neutral = Some(entry);
            } else {
                version.versions.push(entry);
            }
        }
        is_valid.then_some(version)
    }

    /// Reads `#[version("1", "2")]`. Returns `None` after reporting an error.
    pub fn read(inert: &Inert, errors: &mut Errors) -> Option<Self> {
        const EXAMPLE: &str = "#[version(\"2\")]";
        let mut entries = match inert.arguments() {
            Ok(Arguments(entries)) if !entries.is_empty() => entries,
            _ => {
                errors.push(
                    &inert.attribute,
                    format!("`#[version]` needs a version: `{EXAMPLE}`"),
                );
                return None;
            }
        };
        let written = if entries.len() == 1 {
            entries.pop()?
        } else {
            syn::parse_quote!([#(#entries),*])
        };
        Self::new(written, EXAMPLE, errors)
    }

    /// Writes the builder call, such as `.version("1")`.
    pub fn expand(&self) -> TokenStream {
        let versions = &self.versions;
        let first = versions.first().or(self.neutral.as_ref());
        let span = at(first.map_or_else(proc_macro2::Span::call_site, Spanned::span));
        let version = match (&self.neutral, versions.as_slice()) {
            (None, [only]) if !self.is_list => quote_spanned!(span=> #only),
            (None, _) => quote_spanned!(span=> [#(#versions),*]),
            (Some(neutral), []) => quote_spanned!(span=> #neutral),
            (Some(_), _) => quote_spanned! {span=>
                ::pravel::Version::with_neutral(::std::convert::Into::into([#(#versions),*]))
            },
        };
        quote_spanned!(span=> .version(#version))
    }
}

/// A comma-separated list of expressions.
struct Arguments(Vec<Expr>);

impl Parse for Arguments {
    /// Reads expressions up to the end of the input.
    fn parse(input: ParseStream) -> syn::Result<Self> {
        let list = Punctuated::<Expr, Token![,]>::parse_terminated(input)?;
        Ok(Self(list.into_iter().map(unbraced).collect()))
    }
}

/// Tells whether an expression is written `VERSION_NEUTRAL`, also as a path such as `pravel::VERSION_NEUTRAL`.
fn is_neutral(expression: &Expr) -> bool {
    let Expr::Path(path) = expression else {
        return false;
    };
    let last = path.path.segments.last();
    last.is_some_and(|last| last.ident == "VERSION_NEUTRAL")
}

/// Reads the optional path and version in `#[controller("path", version = "1")]`. What cannot be read is reported.
pub fn parse_arguments(
    arguments: TokenStream,
    errors: &mut Errors,
) -> (Option<Expr>, Option<Version>) {
    let (mut path, mut version) = (None, None);
    let shown = display(&arguments);
    let Ok(Arguments(entries)) = syn::parse2(arguments.clone()) else {
        errors.push(arguments, not_a_path(&shown));
        return (path, version);
    };
    let mut has_version = false;
    for (index, entry) in entries.into_iter().enumerate() {
        match entry {
            Expr::Assign(assign) => {
                let key = display(&assign.left);
                if key != "version" {
                    let message =
                        format!("unknown key `{key}`; a controller takes a path and `version`");
                    errors.push(&assign.left, message);
                } else if has_version {
                    let message = "`version` is given twice. List all versions in one: `version = [\"1\", \"2\"]`";
                    errors.push(&assign.left, message);
                } else {
                    version = Version::new(unbraced(*assign.right), "version = \"1\"", errors);
                    has_version = true;
                }
            }
            entry if index == 0 => path = Some(entry),
            _ => {
                errors.push(&arguments, not_a_path(&shown));
                break;
            }
        }
    }
    (path, version)
}

/// Explains that `shown` is not the path of a controller.
fn not_a_path(shown: &str) -> String {
    format!("`{shown}` is not a path. Write `#[controller(\"cats\")]`")
}
