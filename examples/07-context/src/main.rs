//! A command-line program: the modules of an application, and no server.

use context::{app_module::AppModule, tasks::TasksService};
use pravel::prelude::*;

/// Adds the numbers given as arguments, or 1 to 5. Fails when the application cannot start or an argument is not a
/// number.
#[pravel::main]
async fn main() -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut numbers = std::env::args()
        .skip(1)
        .map(|argument| argument.parse())
        .collect::<std::result::Result<Vec<i64>, _>>()?;
    if numbers.is_empty() {
        numbers = vec![1, 2, 3, 4, 5];
    }
    let mut app = Factory::create_application_context::<AppModule>().await?;
    let tasks = app.get::<TasksService>();
    // `pravel::Exception` is not a `std::error::Error`, so it is turned into its text.
    let sum = tasks.sum(&numbers).map_err(|error| error.to_string())?;
    println!("{sum}");
    app.close().await?;
    Ok(())
}
