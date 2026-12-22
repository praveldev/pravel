//! Unit tests for parameters without an attribute.

use quote::quote;

use super::tests::{controller, expand};
use crate::support::testing::assert_errors;

/// Parameters without an attribute give the same code as with the attribute that stands for them.
#[test]
fn inferred_sources() {
    for (inferred, explicit) in [
        (
            quote!(
                #[get(":id/:page")]
                fn f(&self, page: u8, id: i64, filter: Filter) {}
            ),
            quote!(
                #[get(":id/:page")]
                fn f(
                    &self,
                    #[param("page")] page: u8,
                    #[param("id")] id: i64,
                    #[query] filter: Filter,
                ) {
                }
            ),
        ),
        (
            quote!(
                #[sse]
                fn f(&self, filter: Option<Filter>) {}
            ),
            quote!(
                #[get]
                fn f(&self, #[query] filter: Option<Filter>) {}
            ),
        ),
        (
            quote!(
                #[head]
                fn f(&self, filter: Filter) {}
            ),
            quote!(
                #[head]
                fn f(&self, #[query] filter: Filter) {}
            ),
        ),
        (
            quote!(
                #[all(":id")]
                fn f(&self, r#id: i64) {}
            ),
            quote!(
                #[all(":id")]
                fn f(&self, #[param("id")] r#id: i64) {}
            ),
        ),
        (
            quote!(
                #[patch(":id")]
                fn f(&self, #[param("id")] key: Id, mut dto: Vec<Dto>) {}
            ),
            quote!(
                #[patch(":id")]
                fn f(&self, #[param("id")] key: Id, #[body] mut dto: Vec<Dto>) {}
            ),
        ),
        // A field, or the other of query and body, leaves the whole to the parameter without an attribute.
        (
            quote!(
                #[post]
                fn f(&self, #[body("a")] a: A, #[query] b: B, dto: Dto) {}
            ),
            quote!(
                #[post]
                fn f(&self, #[body("a")] a: A, #[query] b: B, #[body] dto: Dto) {}
            ),
        ),
        (
            quote!(
                #[delete]
                fn f(&self, #[query("a")] a: A, dto: Dto) {}
            ),
            quote!(
                #[delete]
                fn f(&self, #[query("a")] a: A, #[query] dto: Dto) {}
            ),
        ),
        // A parameter in a readable part of the path is found, whatever the rest is.
        (
            quote!(
                #[get(PATH)]
                fn f(&self, cat_id: i64) {}
            ),
            quote!(
                #[get(PATH)]
                fn f(&self, #[param("cat_id")] cat_id: i64) {}
            ),
        ),
    ] {
        // Only these cases read the parameter of the controller; the others would have an error about it.
        let reads_controller = inferred.to_string().contains("PATH");
        let path = if reads_controller {
            "cats/:cat_id"
        } else {
            "cats"
        };
        // rustfmt ends a long list of parameters with a comma. Without a constructor, a hash of the block would differ.
        let expand = |item| {
            let output = expand(quote!(#path), quote!(impl Cats { fn constructor(); #item }));
            output.to_string().replace(" ,)", ")")
        };
        let output = expand(inferred);
        assert!(!output.contains("compile_error"), "{output}");
        assert_eq!(output, expand(explicit));
    }
}

/// PI-X: what cannot be inferred is reported once per parameter, with the attributes to add.
#[test]
fn unclear_sources() {
    let unclear = "pravel cannot tell where `x` comes from, because ";
    for (item, expected) in [
        (
            quote!(
                #[post]
                fn f(&self, a: A, b: B, c: C) {}
            ),
            "pravel cannot tell which of `a`, `b` and `c` is the body. Add `#[body]`, `#[query]` or another source to all but one of them",
        ),
        (
            quote!(
                #[post]
                fn f(&self, name: Option<String>, dto: Dto) {}
            ),
            "`name` is a single value. Add `#[body(\"name\")]`, or read the whole body into a struct",
        ),
        (
            quote!(
                #[put(":a/:b")]
                fn f(&self, x: uuid::Uuid) {}
            ),
            "`x` is not in the path, which has `:a` and `:b`. Rename it to `a`, or add `#[param(\"a\")]`",
        ),
        (
            quote!(
                #[put(":id/:x")]
                fn f(&self, x: X, dto: Dto) {}
            ),
            "no parameter reads `:id`. Add `id: ..`, or mark `dto` with `#[body]`",
        ),
        (
            quote!(
                #[all]
                fn f(&self, x: X) {}
            ),
            &format!("{unclear}`#[all]` can have a query and a body"),
        ),
        (
            quote!(
                #[route(r)]
                fn f(&self, x: X) {}
            ),
            &format!("{unclear}`#[route]` can be of any kind"),
        ),
        (
            quote!(
                #[get(PATH)]
                fn f(&self, x: X) {}
            ),
            &format!("{unclear}the path is not a string literal"),
        ),
        (
            quote!(
                #[get]
                fn f(&self, (a, b): X) {}
            ),
            "pravel cannot tell where `(a, b)` comes from, because it has no name. Add `#[param(\"id\")]`",
        ),
        (
            quote!(
                #[post]
                fn f(&self, #[body] a: A, b: B) {}
            ),
            "`a` is already the body. Add `#[query]`, `#[param(..)]` or another source to `b`",
        ),
        (
            quote!(
                #[put]
                fn f(&self, b: B, #[body(Check)] mut a: A) {}
            ),
            "`a` is already the body. Add `#[query]`, `#[param(..)]` or another source to `b`",
        ),
        (
            quote!(
                #[sse]
                fn f(&self, #[query] a: A, b: B) {}
            ),
            "`a` is already the query. Add `#[body]`, `#[param(..)]` or another source to `b`",
        ),
        // Only the first mistake is reported.
        (
            quote!(
                #[get("a", "b")]
                fn f(&self, x: String) {}
            ),
            "`#[get]` takes at most a path",
        ),
        (
            quote!(
                #[get]
                fn f(&self, #[cfg_attr(test, query)] a: A, x: String) {}
            ),
            "`#[query]` is not supported inside `#[cfg_attr]`",
        ),
        (
            quote!(
                #[route]
                fn f(&self, x: String) {}
            ),
            "`#[route]` needs the start of a route",
        ),
    ] {
        assert_errors([(controller(item), expected)]);
    }
}
