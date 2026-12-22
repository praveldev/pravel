//! N2: hand-written modules that import each other, found through `module_depth`.

use std::sync::Arc;

use pravel::prelude::*;

/// Imports [`B`].
struct A;

impl Module for A {
    type Imports = (Arc<B>,);

    /// Creates the module.
    async fn create(_imports: Self::Imports) -> Result<Self> {
        Ok(Self)
    }
}

/// Imports [`A`].
struct B;

impl Module for B {
    type Imports = (Arc<A>,);

    /// Creates the module.
    async fn create(_imports: Self::Imports) -> Result<Self> {
        Ok(Self)
    }
}

const _: usize = module_depth::<A>();

/// Never runs.
fn main() {}
