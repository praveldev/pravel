//! TB-X7: a constructor in a block with a type parameter that only the trait has.

use pravel::prelude::*;

#[injectable]
impl<T: Send + 'static> PipeTransform<T> for Echo {
    fn constructor();

    type Output = T;

    /// Returns the value.
    async fn transform(value: T, _metadata: &ArgumentMetadata) -> Result<T> {
        Ok(value)
    }
}

/// Never runs.
fn main() {}
