//! U3: an `#[injectable]` block without `constructor` and `new`, for a struct without the attribute. For one that has it,
//! the block only adds receivers.

use pravel::prelude::*;

/// Service.
struct CatsService {
    count: u32,
}

#[injectable]
impl CatsService {
    /// Not a constructor.
    fn create() -> Self {
        Self { count: 0 }
    }
}

/// Service whose struct already has the attribute.
#[injectable]
struct DogsService;

#[injectable]
impl DogsService {
    /// Not a constructor.
    fn itself() -> &Self {
        self
    }
}

/// Lists both. `CatsService` is still not injectable.
#[module(providers = [CatsService, DogsService])]
struct Root;

/// Never runs.
fn main() {}
