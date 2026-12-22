//! HTTP routes next to the message handlers.

use pravel::prelude::*;

use crate::math::{History, MathService};

/// Serves the same providers over HTTP, so a browser can read what the messages wrote.
#[controller("math")]
impl MathHttpController {
    fn constructor(math: MathService, history: History);

    /// Returns `a + b`, computed in this process.
    #[get("sum/:a/:b")]
    pub async fn sum(a: i64, b: i64) -> Result<i64> {
        Ok(self.math.sum(&[a, b]))
    }

    /// Returns how many calculations were reported to this process by events.
    #[get("history")]
    pub async fn history() -> Result<usize> {
        Ok(self.history.all().len())
    }
}
