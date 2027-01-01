//! The tool behind `pravel migration:run` and the other commands for the database.

use orm::database::MainDb;

/// Runs the command in the arguments. Add a line `.database::<Other>()` for another database.
#[pravel::main]
async fn main() -> std::process::ExitCode {
    pravel_orm::cli::Cli::new().database::<MainDb>().run().await
}
