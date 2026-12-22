//! The arithmetic itself.

use pravel::prelude::*;

/// Does the calculations. It knows nothing of messages, so HTTP code could use it as well.
#[injectable]
impl MathService {
    /// Adds the numbers. An empty list gives 0.
    pub fn sum(&self, numbers: &[i64]) -> i64 {
        numbers.iter().sum()
    }

    /// Divides, rounding towards zero. Returns `None` when the divisor is 0 or the quotient does not fit.
    pub fn divide(&self, dividend: i64, divisor: i64) -> Option<i64> {
        dividend.checked_div(divisor)
    }
}
