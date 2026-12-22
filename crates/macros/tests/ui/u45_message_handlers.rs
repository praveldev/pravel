//! U16, U17, U20, U22, U28, U32, U34: the mistakes of routes, on message handlers.

use pravel::prelude::*;

/// Has mistakes on its methods.
struct Math;

#[controller]
impl Math {
    /// U16: does not say where `_numbers` comes from.
    #[message_pattern("sum")]
    fn sum(&self, _numbers: Vec<i64>) {}

    /// U17: handles HTTP requests and messages.
    #[get("add")]
    #[message_pattern("add")]
    fn add(&self) {}

    /// U20: has no route.
    fn helper(&self, #[payload] _data: Value) {}

    /// U22: has nine parameters.
    #[event_pattern("many")]
    fn many(
        &self,
        #[payload("a")] _a: u8,
        #[payload("b")] _b: u8,
        #[payload("c")] _c: u8,
        #[payload("d")] _d: u8,
        #[payload("e")] _e: u8,
        #[payload("f")] _f: u8,
        #[payload("g")] _g: u8,
        #[payload("h")] _h: u8,
        #[payload("i")] _i: u8,
    ) {
    }

    /// U28: has a method attribute on a parameter.
    #[message_pattern("pipes")]
    fn pipes(
        &self,
        #[use_pipes(ParseIntPipe)]
        #[payload("id")]
        _id: i64,
    ) {
    }

    /// U32: has a name without quotes.
    #[message_pattern("name")]
    fn name(&self, #[payload(id)] _id: i64) {}
}

/// Has a message handler called `new`.
struct Users;

#[controller]
impl Users {
    /// U34: is not a constructor.
    #[message_pattern("new")]
    fn new(&self) {}
}

/// Never runs.
fn main() {}
