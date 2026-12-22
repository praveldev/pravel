//! U35: `#[injectable]` together with `#[controller]`, in both orders, with and without `new`.

use pravel::prelude::*;

/// Has `new`, and `#[injectable]` below.
struct Cats;

#[controller]
#[injectable]
impl Cats {
    /// Creates the controller.
    fn new() -> Self {
        Self
    }
}

/// Has `new`, and `#[injectable]` above.
struct Dogs;

#[injectable]
#[controller]
impl Dogs {
    /// Creates the controller.
    fn new() -> Self {
        Self
    }
}

/// Has no `new`, and `#[injectable]` below.
struct Birds;

#[controller]
#[injectable]
impl Birds {}

/// Has no `new`, and `#[injectable]` above.
struct Fish;

#[injectable]
#[controller]
impl Fish {}

/// Has no `new`, and `#[injectable]` on the struct as well as above.
#[injectable]
struct Mice;

#[injectable]
#[controller("mice")]
impl Mice {}

/// Has no `new`, and `#[injectable]` on the struct as well as below.
#[injectable]
struct Frogs;

#[controller("frogs")]
#[injectable]
impl Frogs {}

/// Lists the controllers. `Birds` and `Fish` are still not injectable.
#[module(controllers = [Cats, Dogs, Birds, Fish, Mice, Frogs])]
struct Root;

/// Never runs.
fn main() {}
