//! RS-X3: the context in `new`, twice, by value, without its attribute and without the scope.

use pravel::prelude::*;

/// Takes it twice.
struct Twice;

#[injectable(scope = REQUEST)]
impl Twice {
    /// Creates the value.
    fn new(#[context] _a: &ExecutionContext, #[context] _b: &ExecutionContext) -> Self {
        Self
    }
}

/// Takes it by value.
struct Owned;

#[injectable(scope = REQUEST)]
impl Owned {
    /// Creates the value.
    fn new(#[context] _ctx: ExecutionContext) -> Self {
        Self
    }
}

/// Forgets `#[context]`.
struct Bare;

#[injectable(scope = REQUEST)]
impl Bare {
    /// Creates the value.
    fn new(_ctx: &ExecutionContext) -> Self {
        Self
    }
}

/// Forgets the scope.
struct Singleton;

#[injectable]
impl Singleton {
    /// Creates the value.
    fn new(_ctx: &ExecutionContext) -> Self {
        Self
    }
}

/// Never runs.
fn main() {}
