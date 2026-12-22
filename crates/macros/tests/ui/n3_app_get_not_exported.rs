//! N3: `app.get` of a provider that the root module does not export.

use pravel::prelude::*;

/// Provider without dependencies.
#[injectable]
struct Database;

/// Keeps the database to itself.
#[module(providers = [Database])]
struct Root;

/// Asks for it.
async fn read() -> Result<(), AppError> {
    let app = Factory::create::<Root>().await?;
    app.get::<Database>();
    Ok(())
}

/// Never runs.
fn main() {}
