//! EC-R4, EC-X4, EC-X6: an empty class as a value, a class with fields that is not declared, and a mistyped name.

use pravel::prelude::*;

#[injectable]
impl Interceptor for Empty {
    /// Does nothing.
    async fn intercept(_ctx: &ExecutionContext, next: CallHandler<'_>) -> Result<Reply> {
        next.handle().await
    }
}

/// Uses the name as a value.
fn value() {
    let _ = Empty;
}

#[injectable]
impl Forgotten {
    /// Reads a field.
    fn count() -> usize {
        self.count
    }
}

#[controller]
impl ForgottenController {
    /// Reads a field.
    #[get]
    fn count() -> String {
        self.count.to_string()
    }
}

#[injectable]
impl UsersServise {
    /// Helper.
    fn count() -> usize {
        0
    }
}

/// Uses the right name.
#[module(providers = [UsersService])]
struct UsersModule;

/// Never runs.
fn main() {}
