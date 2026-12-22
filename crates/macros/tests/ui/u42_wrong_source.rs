//! U42: sources that do not fit what the handler handles.

use pravel::prelude::*;

/// Controller without fields.
struct Math;

#[controller]
impl Math {
    /// Reads an HTTP request.
    #[message_pattern("sum")]
    fn sum(
        &self,
        #[param("id", ParseIntPipe)] _id: i64,
        #[query("page")] _page: u32,
        #[query] _all: Value,
        #[body] _body: Value,
        #[header("x-role")] _role: String,
    ) {
    }

    /// Reads a part of an HTTP request.
    #[event_pattern("created")]
    fn created(&self, #[body("id")] _id: i64) {}

    /// Reads a message.
    #[post]
    fn find(&self, #[payload] _body: Value, #[payload("id")] _id: i64, #[ctx] _ctx: TcpContext) {}
}

/// Never runs.
fn main() {}
