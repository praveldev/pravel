//! Data that crosses the wire.

use pravel_validation::dto;

/// Payload of the `divide` request.
#[dto(request, response)]
#[derive(Debug, Clone)]
pub struct DivideDto {
    /// The number to divide.
    pub dividend: i64,
    /// The number to divide by.
    pub divisor: i64,
}

/// One finished calculation. It is the payload of the `calculation_done` event and an element of the history.
#[dto(request, response)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Calculation {
    /// `sum` or `divide`.
    pub operation: String,
    /// What it returned.
    pub result: i64,
}
