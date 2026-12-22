//! PI-X6: parameters of which nothing says where they come from.

#![allow(unused_variables)]

use pravel::prelude::*;

/// Controller without fields.
#[injectable]
struct Cats;

/// A query or a body.
#[derive(serde::Deserialize)]
struct Dto;

/// Path of a route.
const PATH: &str = ":id";

#[controller]
impl Cats {
    /// Can have a query and a body.
    #[all("a")]
    fn all(&self, dto: Dto) {}

    /// Has a pattern.
    #[get("b/:id")]
    fn pattern(&self, (a, b): (i64, i64)) {}

    /// Has a path that the macro cannot read.
    #[get(PATH)]
    fn constant(&self, id: i64) {}

    /// Has a route that the macro cannot read.
    #[route(RouteBuilder::get("c/:id"))]
    fn route(&self, id: i64) {}
}

/// Never runs.
fn main() {}
