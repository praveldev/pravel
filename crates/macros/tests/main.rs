//! NM2: a program with `#[pravel::main]`, which does not name the runtime. A panic or an error fails the test.

#![deny(warnings, missing_docs)]

use pravel::prelude::*;

/// Module of the program.
#[module()]
struct AppModule;

/// Serves an application until it is told to stop. Fails when one of the steps does.
#[pravel::main]
async fn main() -> Result<(), AppError> {
    let app = Factory::create::<AppModule>().await?;
    app.shutdown_handle().shutdown();
    app.listen(0).await
}
