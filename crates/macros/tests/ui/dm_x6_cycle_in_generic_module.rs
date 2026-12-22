//! DM-X6: two providers of a generic module need each other. The module that names its parameter finds it.

use std::marker::PhantomData;

use pravel::prelude::*;

/// Needs [`Dogs`].
#[injectable]
struct Cats<O: Send + Sync + 'static> {
    _dogs: Arc<Dogs<O>>,
    _marker: PhantomData<fn() -> O>,
}

/// Needs [`Cats`].
#[injectable]
struct Dogs<O: Send + Sync + 'static> {
    _cats: Arc<Cats<O>>,
}

/// Lists both.
#[module(providers = [Cats<O>, Dogs<O>])]
struct PetsModule<O: Send + Sync + 'static>;

/// Imports it.
#[module(imports = [PetsModule<u8>])]
struct Root;

/// Never runs.
fn main() {}
