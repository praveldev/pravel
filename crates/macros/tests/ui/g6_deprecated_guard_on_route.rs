//! G6: `#[allow]` on one route or parameter does not silence the warnings about the enhancers of another one.

#![deny(deprecated)]

use pravel::prelude::*;

/// Deprecated guard and pipe, which one route may use.
#[deprecated]
#[injectable]
struct Allowed;

/// Deprecated guard, which no route may use.
#[deprecated]
#[injectable]
struct NotAllowed;

#[allow(deprecated)]
impl CanActivate for Allowed {
    /// Lets everyone in.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        Ok(true)
    }
}

#[allow(deprecated)]
impl CanActivate for NotAllowed {
    /// Lets everyone in.
    async fn can_activate(&self, _: &ExecutionContext) -> Result<bool> {
        Ok(true)
    }
}

#[allow(deprecated)]
impl PipeTransform<Value> for Allowed {
    type Output = Value;

    /// Returns the value.
    async fn transform(&self, value: Value, _: &ArgumentMetadata) -> Result<Value> {
        Ok(value)
    }
}

/// Controller without fields.
#[injectable]
struct Cats;

#[controller]
impl Cats {
    /// Uses a deprecated guard on purpose.
    #[get("1")]
    #[allow(deprecated)]
    #[use_guards(Allowed)]
    fn allowed(&self) {}

    /// Uses a deprecated pipe on purpose, and a deprecated guard by accident.
    #[post("2")]
    #[use_guards(NotAllowed)]
    fn mixed(&self, #[allow(deprecated)] #[body(Allowed)] _value: Value) {}
}

/// Never runs.
fn main() {}
