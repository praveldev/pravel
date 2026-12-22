//! U33: `Arc<Reflector>` in a constructor and in a module. The messages are those of T1, with a note
//! about `Reflector`.

use std::sync::Arc;

use pravel::prelude::*;

/// Takes the reflector like a provider.
struct Roles;

#[injectable]
impl Roles {
    /// Creates the guard.
    fn new(_reflector: Arc<Reflector>) -> Self {
        Self
    }
}

/// Lists the class.
#[module(providers = [Roles])]
struct Root {
    /// Is not shared either.
    reflector: Arc<Reflector>,
}

/// Module without content.
#[module()]
struct Empty;

/// Has exactly one import, where rustc asks that module for the export.
#[module(imports = [Empty])]
struct OneImport {
    /// Is not shared here either.
    reflector: Arc<Reflector>,
}

/// Never runs.
fn main() {}
