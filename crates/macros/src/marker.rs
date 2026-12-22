//! `#[use_guards]` and the other attributes that `#[controller]` reads. On their own they only report misplacement.

use proc_macro2::{Span, TokenStream};
use quote::quote;

/// Returns the item unchanged, with an error on the attribute called `name`.
pub fn misplaced(name: &str, item: &TokenStream) -> TokenStream {
    let error = syn::Error::new(
        Span::call_site(),
        format!(
            "`#[{name}]` is read by `#[controller]`. Move it below `#[controller]`, or onto a route method"
        ),
    )
    .to_compile_error();
    quote!(#item #error)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The item survives, followed by the error.
    #[test]
    fn keeps_the_item() {
        let output = misplaced(
            "use_guards",
            &quote!(
                struct Cats;
            ),
        )
        .to_string();
        assert!(output.starts_with("struct Cats ;"), "{output}");
        assert!(output.contains("`#[use_guards]` is read by `#[controller]`"));
    }
}
