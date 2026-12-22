//! NM-X5: mistakes in the body are reported there.

use pravel::prelude::*;

/// Never runs.
#[pravel::main]
async fn main() -> Result<(), AppError> {
    let count: u8 = "a";
    let _ = count;
    std::fs::read("a")?;
    if count > 1 {
        return Ok(1);
    }
    Ok("done")
}
