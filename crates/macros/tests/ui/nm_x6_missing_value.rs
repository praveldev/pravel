//! NM-X6: a body without the value that `main` returns.

use pravel::prelude::*;

/// Never runs.
#[pravel::main]
async fn main() -> Result<(), AppError> {
    println!("done");
}
