//! U27: custom providers outside `providers`.

use pravel::prelude::*;

/// Provider without dependencies.
#[injectable]
struct Clock;

/// Never called.
async fn connect() -> Result<u8> {
    Ok(1)
}

/// Has custom providers in every other list.
#[module(
    imports = [{ provide: Clock, use_class: Clock }],
    controllers = [{ provide: Clock, use_class: Clock }],
    providers = [
        Clock,
        { provide: u8, use_factory: connect, inject: [{ provide: Clock, use_class: Clock }] },
    ],
    exports = [{ provide: Clock, use_class: Clock }],
)]
struct Root;

/// Never runs.
fn main() {}
