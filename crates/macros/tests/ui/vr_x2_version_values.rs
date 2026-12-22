//! VR-X2: `#[version]` empty and twice, versions that are not strings, and unknown keys.

use pravel::prelude::*;

/// Controller without fields.
#[injectable]
struct Cats;

#[controller("cats", version = 1)]
impl Cats {
    /// Has no version.
    #[get("a")]
    #[version]
    fn empty(&self) {}

    /// Has two attributes.
    #[get("b")]
    #[version("1")]
    #[version("2")]
    fn twice(&self) {}

    /// Has a number in a list.
    #[get("c")]
    #[version("1", 2)]
    fn number(&self) {}
}

/// Controller without fields.
#[injectable]
struct Dogs;

#[controller("dogs", host = "example.com")]
impl Dogs {}

/// Controller without fields.
#[injectable]
struct Birds;

#[controller("birds", version = true)]
impl Birds {}

/// Never runs.
fn main() {}
