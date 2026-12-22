//! T-OA-21 and T-OA-22: what `#[controller]` says about the types and the text of its routes, with a small describing
//! crate in this file.

#![deny(warnings, missing_docs)]
// Clippy allows `unwrap` in test functions only.
#![allow(clippy::unwrap_used)]

use std::any::{Any, type_name};

use pravel::{DescribedBy, Typed, prelude::*};
use serde::{Deserialize, Serialize};

/// Stands for a crate such as `pravel-openapi`: it collects the names of the types it can describe.
#[derive(Default)]
struct Names(Vec<&'static str>);

/// A type that `Names` can describe.
trait Described {}

impl Described for u8 {}
impl Described for Order {}
impl<T: Described> Described for Vec<T> {}

impl<T: Described + 'static> DescribedBy<Names> for Typed<T> {
    /// Adds the name of the type.
    fn describe(target: &mut dyn Any) {
        if let Some(Names(names)) = target.downcast_mut() {
            names.push(type_name::<T>());
        }
    }
}

/// A described type.
#[derive(Serialize, Deserialize)]
pub struct Order {
    id: u8,
}

/// A type without a description.
#[derive(Serialize, Deserialize)]
pub struct Plain {
    id: u8,
}

/// Another name for a result.
type Answer = Result<Vec<Order>, Exception>;

/// Controller with a route of every form.
#[controller("orders")]
impl Orders {
    /// Places an order.
    ///
    /// For the caller.
    #[post(":id")]
    fn place(id: u8, order: Order) -> Result<Order> {
        Ok(Order { id: order.id + id })
    }

    /** Lists the orders. */
    #[get]
    async fn list(#[query("page")] _page: Option<u8>) -> Answer {
        Ok(Vec::new())
    }

    #[doc = include_str!("common/mod.rs")]
    #[put]
    fn replace(plain: Plain) -> Plain {
        plain
    }

    #[allow(missing_docs)]
    #[get("hidden")]
    fn hidden() -> Result<impl Serialize + use<>> {
        Ok(1_u8)
    }

    /// Returns borrowed text.
    #[get("text")]
    fn text() -> &'static str {
        "text"
    }

    /// Returns nothing.
    #[delete]
    fn clear() {}
}

/// A generic controller, which cannot promise that `T` is described.
#[injectable]
pub struct Generic<T: Send + Sync + 'static> {
    marker: std::marker::PhantomData<fn() -> T>,
}

#[controller("generic")]
impl<T: Serialize + Default + Send + Sync + 'static> Generic<T> {
    /// Returns the default.
    #[get]
    fn index() -> T {
        let _ = self.marker;
        T::default()
    }

    /// Returns a described type.
    #[get("known")]
    fn known() -> u8 {
        1
    }
}

/// Lists the controllers.
#[module(controllers = [Orders, Generic<u8>])]
struct AppModule;

/// The types that were described, and the text, of each handler.
#[tokio::test]
async fn routes_describe_themselves() {
    let mut app = Factory::create::<AppModule>().await.unwrap();
    app.init().await.unwrap();
    let mut found = Vec::new();
    for description in app
        .routes()
        .unwrap()
        .iter()
        .flat_map(|one| one.descriptions())
    {
        let mut names = Names::default();
        for known in &description.types.known {
            known.describe(&mut names);
        }
        let names: Vec<_> = names
            .0
            .iter()
            .map(|name| name.replace("descriptions::", ""))
            .collect();
        let name = description.handler.name().to_owned();
        found.push((name, names.join(" "), description.types.comment));
    }
    found.sort();
    let expected = [
        ("clear", "", Some(" Returns nothing.")),
        ("hidden", "", None),
        ("index", "", Some(" Returns the default.")),
        ("known", "u8", Some(" Returns a described type.")),
        (
            "list",
            "alloc::vec::Vec<Order>",
            Some(" Lists the orders. "),
        ),
        (
            "place",
            "u8 Order Order",
            Some(" Places an order.\n\n For the caller."),
        ),
        ("replace", "", None),
        ("text", "", Some(" Returns borrowed text.")),
    ];
    assert_eq!(
        found,
        expected.map(|(name, types, text)| (name.to_owned(), types.to_owned(), text))
    );
}
