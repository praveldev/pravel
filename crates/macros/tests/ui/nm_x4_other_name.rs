//! NM-X4: another function than `main`, whose callers add no error.

/// Not the start.
#[pravel::main]
async fn start(port: u16) -> u16 {
    port
}

/// Calls it.
async fn call() -> u16 {
    start(1).await
}

/// Never runs.
fn main() {
    drop(call());
}
