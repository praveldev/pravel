//! Entry point of the sample application.

use cats_app::{app_module::AppModule, common::DbErrorFilter};
use pravel::prelude::*;

/// Installs the logger, then serves the application on port 3000 until SIGINT or SIGTERM. Fails when initialization or serving fails.
#[pravel::main]
async fn main() -> Result<(), AppError> {
    // pravel logs through `tracing`; nothing is printed without a subscriber such as this one.
    tracing_subscriber::fmt().init();
    let mut app = Factory::create::<AppModule>().await?;
    app.use_global_filters(DbErrorFilter);
    // Versions in the path: `describe` answers at `/v2/cats/:id`. The other routes declare no version.
    app.enable_versioning(VersioningOptions::uri());
    app.enable_shutdown_hooks();
    app.listen(3000).await
}
