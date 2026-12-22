//! Data that crosses the wire.

use serde::{Deserialize, Serialize};

/// Payload of the `divide` request.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DivideDto {
    /// The number to divide.
    pub dividend: i64,
    /// The number to divide by.
    pub divisor: i64,
}

/// One finished calculation. It is the payload of the `calculation_done` event and an element of the history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Calculation {
    /// `sum` or `divide`.
    pub operation: String,
    /// What it returned.
    pub result: i64,
}
