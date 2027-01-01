//! HK-X10: a hook in a further block of a request-scoped class, where the attribute does not see the scope.

use std::marker::PhantomData;

use pravel::prelude::*;

/// Class.
pub struct Tenant;

#[injectable(scope = REQUEST)]
impl Tenant {
    /// Creates the instance.
    fn new() -> Self {
        Self
    }
}

#[injectable]
impl Tenant {
    /// Would never run.
    async fn on_module_init() -> Result<()> {
        Ok(())
    }
}

/// Class with a parameter.
pub struct Rows<T>(PhantomData<T>);

#[injectable(scope = REQUEST)]
impl<T: Send + Sync + 'static> Rows<T> {
    /// Creates the instance.
    fn new() -> Self {
        Self(PhantomData)
    }
}

#[injectable]
impl<T: Send + Sync + 'static> OnModuleDestroy for Rows<T> {
    /// Would never run.
    async fn on_module_destroy() -> Result<()> {
        Ok(())
    }
}

/// Never runs.
fn main() {}
