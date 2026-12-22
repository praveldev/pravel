//! U4: `new` with `self`, with generics, with `impl Trait` and with 17 parameters.

use pravel::prelude::*;

/// Provider.
struct A;

#[injectable]
impl A {
    /// Takes `self`.
    fn new(&self) -> Self {
        Self
    }
}

/// Provider.
struct B;

#[injectable]
impl B {
    /// Has a generic parameter.
    fn new<T>(_value: T) -> Self {
        Self
    }
}

/// Provider.
struct C;

#[injectable]
impl C {
    /// Hides a generic parameter.
    fn new(_value: impl Clone) -> Self {
        Self
    }
}

/// Provider.
struct D;

/// Short name.
type R = Reflector;

#[injectable]
impl D {
    /// Has one parameter too many.
    #[rustfmt::skip]
    fn new(
        _1: R, _2: R, _3: R, _4: R, _5: R, _6: R, _7: R, _8: R, _9: R,
        _10: R, _11: R, _12: R, _13: R, _14: R, _15: R, _16: R, _17: R,
    ) -> Self {
        Self
    }
}

/// Never runs.
fn main() {}
