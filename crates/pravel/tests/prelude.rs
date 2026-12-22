//! What `use pravel::prelude::*;` brings into scope, and what takes precedence over it.

#![deny(warnings)]

/// The prelude alone provides `Arc`.
mod prelude_only {
    use pravel::prelude::*;

    /// Shares a number.
    pub fn share() -> Arc<u8> {
        Arc::new(1)
    }
}

/// Code written before the prelude had `Arc` imports it as well.
mod own_std_import {
    use std::sync::Arc;

    use pravel::prelude::*;

    /// Shares a status, so that both imports are used.
    pub fn share() -> Arc<StatusCode> {
        Arc::new(StatusCode::OK)
    }
}

/// A module with a type of its own called `Arc`.
mod own_type {
    use pravel::prelude::*;

    /// Part of a circle, with a status so that the prelude is used.
    pub struct Arc(pub StatusCode);

    /// Creates the type of this module.
    pub fn create() -> Arc {
        Arc(StatusCode::OK)
    }
}

/// A module that imports another type called `Arc`.
mod own_import {
    use pravel::prelude::*;

    use super::own_type::Arc;

    /// Creates the imported type.
    pub fn create() -> Arc {
        Arc(StatusCode::CREATED)
    }
}

/// `Arc` comes from the prelude, may be imported again without a warning, and gives way to a user's own name.
#[test]
fn arc_in_the_prelude() {
    let shared: std::sync::Arc<u8> = prelude_only::share();
    assert_eq!(*shared, 1);
    assert_eq!(*own_std_import::share(), pravel::StatusCode::OK);
    assert_eq!(own_type::create().0, pravel::StatusCode::OK);
    assert_eq!(own_import::create().0, pravel::StatusCode::CREATED);
}
